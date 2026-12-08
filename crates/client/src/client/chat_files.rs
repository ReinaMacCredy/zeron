use serde_json::json;
use zeron_proto::{
    WorkspaceDirectoryPage, WorkspaceEntryKind, WorkspaceFileText, WorkspaceImageChunk,
    WorkspaceReadOnlyReason,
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
        let mut files = Vec::new();
        let mut cursor: Option<String> = None;
        for page in 0..MAX_PAGES {
            let mut params = json!({ "chatId": chat_id, "directory": dir, "includeIgnored": true });
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let listed: WorkspaceDirectoryPage = self
                .host_call(&device, methods::LIST_WORKSPACE_DIRECTORY, params)
                .await?;
            files.extend(
                listed
                    .entries
                    .into_iter()
                    .filter(|e| e.kind != WorkspaceEntryKind::Directory)
                    .map(|e| (e.path, e.size)),
            );
            match listed.next_cursor {
                Some(next) if page + 1 < MAX_PAGES => cursor = Some(next),
                Some(_) => {
                    return Ok(ChatFolder {
                        files,
                        whole: false,
                    });
                }
                None => {
                    return Ok(ChatFolder {
                        files,
                        whole: !listed.truncated,
                    });
                }
            }
        }
        Ok(ChatFolder {
            files,
            whole: false,
        })
    }

    async fn chat_file_text(
        &self,
        device: &str,
        chat_id: &str,
        path: &str,
    ) -> Result<WorkspaceFileText> {
        self.host_call(
            device,
            methods::READ_WORKSPACE_FILE,
            json!({ "chatId": chat_id, "path": path }),
        )
        .await
    }

    pub async fn chat_file_size(&self, chat_id: &str, path: &str) -> Result<u64> {
        let (device, _) = self.chat_place(chat_id)?;
        let file = self.chat_file_text(&device, chat_id, path).await?;
        if file.read_only_reason == Some(WorkspaceReadOnlyReason::NotRegularFile) {
            return Err(ClientError::NotFound(path.to_owned()));
        }
        Ok(file.size)
    }

    pub async fn read_chat_file(&self, chat_id: &str, path: &str) -> Result<Vec<u8>> {
        let (device, cwd) = self.chat_place(chat_id)?;
        let root = cwd.trim_end_matches('/');
        let path = path
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|rest| !rest.is_empty() && !root.is_empty())
            .unwrap_or(path);
        if !picture(path) {
            let file = self.chat_file_text(&device, chat_id, path).await?;
            return file
                .text
                .map(String::into_bytes)
                .ok_or_else(|| ClientError::Unsupported("a preview of this kind of file".into()));
        }
        if !path.starts_with('/') {
            let whole = format!("{}/{path}", cwd.trim_end_matches('/'));
            return Ok(self
                .read_attachment(&device, &whole)
                .await?
                .as_ref()
                .clone());
        }
        let mut out = Vec::new();
        let mut hash: Option<String> = None;
        loop {
            let chunk: WorkspaceImageChunk = self
                .host_call(
                    &device,
                    methods::READ_WORKSPACE_IMAGE,
                    json!({
                        "chatId": chat_id,
                        "path": path,
                        "expectedCheckoutId": "",
                        "offset": out.len(),
                        "expectedContentHash": hash,
                    }),
                )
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
            hash = Some(chunk.content_hash);
        }
    }
}
