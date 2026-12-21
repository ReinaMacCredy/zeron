use serde_json::{Value, json};
use zeron_proto::device_paths::{drive_path, expand_home};
use zeron_proto::{
    FolderListing, ListWorkspaceDirectoryRequest, WorkspaceDirectoryPage, WorkspaceEntry,
    WorkspaceEntryKind, WorkspaceFileText, WorkspaceImageChunk, WorkspaceReadOnlyReason,
    WorkspaceTarget,
};
use zeron_rpc::methods;

use super::Client;
use crate::error::{ClientError, Result};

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

    pub async fn read_project_file(
        &self,
        device: &str,
        space_id: &str,
        path: &str,
    ) -> Result<Vec<u8>> {
        let target = json!({ "spaceId": space_id });
        if picture(path) {
            // The host reads a project picture only for the checkout it last listed.
            let request = ListWorkspaceDirectoryRequest {
                target: WorkspaceTarget {
                    chat_id: None,
                    space_id: Some(space_id.to_owned()),
                    checkout_path: None,
                },
                directory: path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned(),
                include_ignored: true,
                cursor: None,
            };
            let listed: WorkspaceDirectoryPage = self
                .host_call(device, methods::LIST_WORKSPACE_DIRECTORY, json!(request))
                .await?;
            let checkout = listed.checkout_id.unwrap_or_default();
            return self
                .workspace_picture(device, target, path, &checkout)
                .await;
        }
        self.workspace_text(device, target, path)
            .await?
            .text
            .map(String::into_bytes)
            .ok_or_else(|| ClientError::Unsupported("a preview of this kind of file".into()))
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

    async fn workspace_picture(
        &self,
        device: &str,
        mut params: Value,
        path: &str,
        checkout: &str,
    ) -> Result<Vec<u8>> {
        params["path"] = json!(path);
        params["expectedCheckoutId"] = json!(checkout);
        let mut out = Vec::new();
        loop {
            params["offset"] = json!(out.len());
            let chunk: WorkspaceImageChunk = self
                .host_call(device, methods::READ_WORKSPACE_IMAGE, params.clone())
                .await?;
            let data = crate::live::b64::decode(&chunk.data)
                .ok_or_else(|| ClientError::HostError("picture data is not base64".into()))?;
            if data.is_empty() && !chunk.done {
                return Err(ClientError::HostError(
                    "picture read made no progress".into(),
                ));
            }
            out.extend(data);
            if chunk.done {
                return Ok(out);
            }
            params["expectedContentHash"] = json!(chunk.content_hash);
        }
    }

    /// A chat's file and folder as its host reads them: a Windows host's with
    /// `/` (its agents write `\`), and `~/…` under that host's home, which its
    /// folder listing names.
    async fn host_place(&self, device: &str, cwd: &str, path: &str) -> Result<(String, String)> {
        let windows = drive_path(cwd);
        let slashed = |s: &str| {
            if windows {
                s.replace('\\', "/")
            } else {
                s.to_owned()
            }
        };
        let mut path = slashed(path);
        if path.starts_with("~/") {
            let home: FolderListing = self
                .host_call(device, methods::LIST_FOLDERS, json!({}))
                .await?;
            if let Some(whole) = expand_home(&path, &home.path) {
                path = slashed(&whole);
            }
        }
        Ok((slashed(cwd), path))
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

    pub async fn read_chat_file(&self, chat_id: &str, path: &str) -> Result<Vec<u8>> {
        let (device, cwd) = self.chat_place(chat_id)?;
        let (cwd, file) = self.host_place(&device, &cwd, path).await?;
        let path = within(&file, cwd.trim_end_matches('/')).unwrap_or(&file);
        if !picture(path) {
            let file = self
                .workspace_text(&device, json!({ "chatId": chat_id }), path)
                .await?;
            return file
                .text
                .map(String::into_bytes)
                .ok_or_else(|| ClientError::Unsupported("a preview of this kind of file".into()));
        }
        if !path.starts_with('/') && !drive_path(path) {
            let whole = format!("{}/{path}", cwd.trim_end_matches('/'));
            return Ok(self
                .read_attachment(&device, &whole)
                .await?
                .as_ref()
                .clone());
        }
        self.workspace_picture(&device, json!({ "chatId": chat_id }), path, "")
            .await
    }
}
