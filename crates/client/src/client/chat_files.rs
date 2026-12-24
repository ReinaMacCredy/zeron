use std::sync::Arc;

use serde_json::{Value, json};
use zeron_proto::device_paths::{drive_path, expand_home};
use zeron_proto::{
    FolderListing, ListWorkspaceDirectoryRequest, WorkspaceDirectoryPage, WorkspaceEntry,
    WorkspaceEntryKind, WorkspaceFileText, WorkspaceReadOnlyReason, WorkspaceTarget,
};
use zeron_rpc::methods;

use super::{Backend, Client};
use crate::attachments::{FileLoad, HostFile, Place, Remote, Revision, in_foreground, may_ask};
use crate::error::{ClientError, Result};
use crate::live::relay::{Arrived, READ_PIECE_BYTES, read_chunks};

const MAX_PAGES: usize = 64;
const PICTURES: [&str; 9] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff",
];

pub struct ChatFolder {
    pub files: Vec<(String, Option<u64>)>,
    pub whole: bool,
}

fn picture(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| PICTURES.contains(&ext.to_ascii_lowercase().as_str()))
}

// (A drive's folder whatever its case: `c:/users/…` is `C:\Users\…`.)
fn within<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let head = path.get(..root.len())?;
    let same = if drive_path(root) {
        head.eq_ignore_ascii_case(root)
    } else {
        head == root
    };
    path[root.len()..]
        .strip_prefix('/')
        .filter(|rest| same && !rest.is_empty() && !root.is_empty())
}

/// A chat's folder and file with `/` on every host: a Windows host's agents write `\`.
fn chat_path(cwd: &str, path: &str) -> (String, String) {
    let slashed = |s: &str| {
        if drive_path(cwd) {
            s.replace('\\', "/")
        } else {
            s.to_owned()
        }
    };
    (slashed(cwd), slashed(path))
}

fn picture_below(cwd: &str, path: &str) -> Option<String> {
    let cwd = cwd.trim_end_matches('/');
    let below = within(path, cwd).unwrap_or(path);
    let whole = !below.starts_with('/') && !below.starts_with("~/") && !drive_path(below);
    (whole && picture(below)).then(|| format!("{cwd}/{below}"))
}

fn remote(device: &str, place: Place, fit: Option<[u32; 2]>) -> Remote {
    Remote {
        device: device.to_owned(),
        place,
        fit,
    }
}

/// How the host is asked for a file, once it is clear where that is.
enum Asked {
    Whole(String),
    Picture(Value),
    Text { target: Value, path: String },
}

impl Asked {
    fn picture(mut target: Value, path: &str, checkout: &str) -> Self {
        target["path"] = json!(path);
        target["expectedCheckoutId"] = json!(checkout);
        Self::Picture(target)
    }
}

fn piece_of(
    picture: &Value,
    (offset, limit): (u64, u64),
    known: Option<&str>,
    fit: Option<[u32; 2]>,
) -> Value {
    let mut params = picture.clone();
    params["offset"] = json!(offset);
    params["limit"] = json!(limit);
    params["expectedContentHash"] = json!(known);
    params["fit"] = json!(fit);
    params
}

impl Client {
    fn chat_place(&self, chat_id: &str) -> Result<(String, String)> {
        let chat = self
            .chat(chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let cwd = chat
            .cwd
            .ok_or_else(|| ClientError::NotFound(format!("{chat_id} has no folder")))?;
        Ok((chat.device_id, cwd))
    }

    pub async fn chat_folder(&self, chat_id: &str, dir: &str) -> Result<ChatFolder> {
        let (device, _) = self.chat_place(chat_id)?;
        let target = WorkspaceTarget {
            chat_id: Some(chat_id.to_owned()),
            space_id: None,
            checkout_path: None,
        };
        let (entries, whole) = self.workspace_folder(&device, target, dir, true).await?;
        let files = entries
            .into_iter()
            .filter(|e| e.kind != WorkspaceEntryKind::Directory)
            .map(|e| (e.path, e.size))
            .collect();
        Ok(ChatFolder { files, whole })
    }

    /// One folder's entries, and whether that is all of them.
    pub async fn workspace_folder(
        &self,
        device: &str,
        target: WorkspaceTarget,
        dir: &str,
        include_ignored: bool,
    ) -> Result<(Vec<WorkspaceEntry>, bool)> {
        let mut entries = Vec::new();
        let mut request = ListWorkspaceDirectoryRequest {
            target,
            directory: dir.to_owned(),
            include_ignored,
            cursor: None,
        };
        for _ in 0..MAX_PAGES {
            let listed: WorkspaceDirectoryPage = self
                .host_call(device, methods::LIST_WORKSPACE_DIRECTORY, json!(request))
                .await?;
            entries.extend(listed.entries);
            if listed.next_cursor.is_none() {
                return Ok((entries, !listed.truncated));
            }
            request.cursor = listed.next_cursor;
        }
        Ok((entries, false))
    }

    /// A page or a picture of a chat. In a row, once asked for it goes on, whoever scrolls away.
    pub fn open_attachment(
        &self,
        device: &str,
        path: &str,
        viewer: bool,
        fit: Option<[u32; 2]>,
    ) -> FileLoad {
        let place = Place::Whole(path.to_owned());
        FileLoad::new(self, remote(device, place, fit), viewer)
    }

    /// A file for a viewer that opens at once, and whose closing ends the download.
    pub fn open_chat_file(&self, chat_id: &str, path: &str, fit: Option<[u32; 2]>) -> FileLoad {
        let chat = self.chat(chat_id);
        let device = chat.as_ref().map(|chat| chat.device_id.clone());
        // The way its row in the chat asks for it too.
        let whole = chat
            .and_then(|chat| chat.cwd)
            .map(|cwd| chat_path(&cwd, path))
            .and_then(|(cwd, path)| picture_below(&cwd, &path));
        let place = whole.map_or_else(
            || Place::Chat {
                chat_id: chat_id.to_owned(),
                path: path.to_owned(),
            },
            Place::Whole,
        );
        FileLoad::new(self, remote(&device.unwrap_or_default(), place, fit), true)
    }

    pub fn open_project_file(
        &self,
        device: &str,
        space_id: &str,
        path: &str,
        fit: Option<[u32; 2]>,
    ) -> FileLoad {
        let place = Place::Project {
            space_id: space_id.to_owned(),
            path: path.to_owned(),
        };
        FileLoad::new(self, remote(device, place, fit), true)
    }

    pub(crate) async fn fetch(&self, file: &Remote, have: &Arrived) -> Result<HostFile> {
        match self.asked(file).await? {
            Asked::Whole(path) => match self.inner.backend() {
                Backend::Demo(demo) => Ok(HostFile::lasting(demo.read_attachment(&path).await?)),
                Backend::Live(live) => {
                    let relay = &live.relay;
                    relay
                        .read_attachment(&self.inner, &file.device, &path, file.fit, have)
                        .await
                }
            },
            Asked::Picture(params) => {
                read_chunks(have, |offset, limit| {
                    let known = have.revision().filter(|_| offset > 0);
                    let params = piece_of(&params, (offset, limit), known.as_deref(), file.fit);
                    async move {
                        may_ask(&self.inner, have).await;
                        let method = methods::READ_WORKSPACE_IMAGE;
                        self.inner.host_rpc(&file.device, method, params).await
                    }
                })
                .await
            }
            Asked::Text { target, path } => {
                in_foreground(&self.inner).await;
                let read = self.workspace_text(&file.device, target, &path).await?;
                let text = read.text.ok_or_else(|| {
                    ClientError::Unsupported("a preview of this kind of file".into())
                })?;
                Ok(HostFile {
                    bytes: Arc::new(text.into_bytes()),
                    revision: read.content_hash.map_or(Revision::Unsaid, Revision::At),
                    reduced: false,
                })
            }
        }
    }

    /// A host that names a file's revision keeps to the size it is asked for, too; an older one does neither.
    pub(crate) async fn sends_small_pieces(&self, file: &Remote) -> bool {
        let (Place::Whole(path), Some(live)) = (&file.place, self.inner.live()) else {
            return false;
        };
        in_foreground(&self.inner).await;
        let now = live.relay.attachment_revision(&file.device, path).await;
        matches!(now, Ok(Revision::At(_)))
    }

    /// Whether a copy from before is worth another read: a picture's host says so, a text is read again.
    pub(crate) async fn may_have_changed(&self, file: &Remote, known: &HostFile) -> Result<bool> {
        let Revision::At(revision) = &known.revision else {
            return Ok(false);
        };
        match self.asked(file).await? {
            Asked::Whole(path) => {
                let Some(live) = self.inner.live() else {
                    return Ok(false);
                };
                let now = live.relay.attachment_revision(&file.device, &path).await?;
                Ok(now != known.revision)
            }
            Asked::Picture(params) => {
                let (end, fit) = (known.bytes.len() as u64, file.fit.filter(|_| known.reduced));
                let params = piece_of(&params, (end, READ_PIECE_BYTES), Some(revision), fit);
                let method = methods::READ_WORKSPACE_IMAGE;
                match self.inner.host_rpc(&file.device, method, params).await {
                    Ok(_) => Ok(false),
                    Err(ClientError::HostError(_)) => Ok(true),
                    Err(err) => Err(err),
                }
            }
            Asked::Text { .. } => Ok(true),
        }
    }

    async fn asked(&self, file: &Remote) -> Result<Asked> {
        match &file.place {
            Place::Whole(path) => Ok(Asked::Whole(path.clone())),
            Place::Chat { chat_id, path } => {
                let (device, cwd) = self.chat_place(chat_id)?;
                let (cwd, path) = self.host_place(&device, &cwd, path).await?;
                if let Some(whole) = picture_below(&cwd, &path) {
                    return Ok(Asked::Whole(whole));
                }
                let target = json!({ "chatId": chat_id });
                let path = within(&path, cwd.trim_end_matches('/')).unwrap_or(&path);
                Ok(if picture(path) {
                    Asked::picture(target, path, "")
                } else {
                    Asked::Text {
                        target,
                        path: path.to_owned(),
                    }
                })
            }
            Place::Project { space_id, path } => {
                let target = json!({ "spaceId": space_id });
                if !picture(path) {
                    return Ok(Asked::Text {
                        target,
                        path: path.clone(),
                    });
                }
                // The host reads a project picture only for the checkout it last listed.
                let request = ListWorkspaceDirectoryRequest {
                    target: WorkspaceTarget {
                        chat_id: None,
                        space_id: Some(space_id.clone()),
                        checkout_path: None,
                    },
                    directory: path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned(),
                    include_ignored: true,
                    cursor: None,
                };
                let listed: WorkspaceDirectoryPage = self
                    .host_call(
                        &file.device,
                        methods::LIST_WORKSPACE_DIRECTORY,
                        json!(request),
                    )
                    .await?;
                let checkout = listed.checkout_id.unwrap_or_default();
                Ok(Asked::picture(target, path, &checkout))
            }
        }
    }

    async fn workspace_text(
        &self,
        device: &str,
        mut params: Value,
        path: &str,
    ) -> Result<WorkspaceFileText> {
        params["path"] = json!(path);
        self.host_call(device, methods::READ_WORKSPACE_FILE, params)
            .await
    }

    /// A chat's file and folder as its host reads them: a Windows host's with
    /// `/` (its agents write `\`), and `~/…` under that host's home, which its
    /// folder listing names.
    async fn host_place(&self, device: &str, cwd: &str, path: &str) -> Result<(String, String)> {
        let (cwd, mut path) = chat_path(cwd, path);
        if path.starts_with("~/") {
            let home: FolderListing = self
                .host_call(device, methods::LIST_FOLDERS, json!({}))
                .await?;
            if let Some(whole) = expand_home(&path, &home.path) {
                path = chat_path(&cwd, &whole).1;
            }
        }
        Ok((cwd, path))
    }

    pub async fn chat_file_size(&self, chat_id: &str, path: &str) -> Result<u64> {
        let (device, cwd) = self.chat_place(chat_id)?;
        let (_, path) = self.host_place(&device, &cwd, path).await?;
        let file = self
            .workspace_text(&device, json!({ "chatId": chat_id }), &path)
            .await?;
        if file.read_only_reason == Some(WorkspaceReadOnlyReason::NotRegularFile) {
            return Err(ClientError::NotFound(path));
        }
        Ok(file.size)
    }
}
