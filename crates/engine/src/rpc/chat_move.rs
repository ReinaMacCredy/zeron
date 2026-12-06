use std::path::Path;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use zeron_proto::{Chat, ChatConfig, HarnessId, SessionStatus};

use super::*;
use crate::chat_move::{self, WorkPackage};
use crate::workspace_host::{HandoffPlace, linked_worktree_root};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveChatParams {
    source_chat_id: String,
    chat_id: String,
    to_device_id: String,
    #[serde(default)]
    continuation: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdoptMovedChatParams {
    move_id: String,
    chat_id: String,
    from_device_id: String,
    source_chat_id: String,
    source_title: String,
    space_id: String,
    package: WorkPackage,
    packet: String,
    from_harness: HarnessId,
    #[serde(default)]
    from_model: Option<String>,
    #[serde(default)]
    config: Option<ChatConfig>,
    #[serde(default)]
    continuation: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadMoveBundleParams {
    move_id: String,
    offset: u64,
}

fn failed(err: impl std::fmt::Display) -> RpcError {
    RpcError::Failed(err.to_string())
}

// Process-wide: the app's and each peer's connections are served by separate EngineRpc values.
static BUNDLES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, std::path::PathBuf>>,
> = std::sync::LazyLock::new(Default::default);

fn bundles() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, std::path::PathBuf>>
{
    BUNDLES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveChatTargetsParams {
    chat_id: String,
}

impl EngineRpc {
    fn move_targets(&self, chat: &Chat) -> Result<Vec<zeron_proto::handoff::MoveTarget>, RpcError> {
        let spaces = self.workspace.read_spaces().map_err(failed)?;
        let devices = self.workspace.read_devices().map_err(failed)?;
        Ok(zeron_proto::handoff::move_targets(chat, &spaces, &devices))
    }

    pub(super) fn move_chat_targets(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: MoveChatTargetsParams = parse_params(params)?;
        let chat = self
            .workspace
            .chat(&p.chat_id)
            .map_err(failed)?
            .ok_or_else(|| failed(format!("no such chat: {}", p.chat_id)))?;
        RpcReply::value(&serde_json::json!({ "targets": self.move_targets(&chat)? }))
    }

    pub(super) async fn move_chat(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: MoveChatParams = parse_params(params)?;
        if let Some(existing) = self.workspace.chat(&p.chat_id).map_err(failed)? {
            return RpcReply::value(&existing);
        }
        let source = self
            .workspace
            .chat(&p.source_chat_id)
            .map_err(failed)?
            .filter(|chat| chat.device_id == self.doc_host.device_id())
            .ok_or_else(|| failed("This device doesn't run that chat."))?;
        if let Some(session) = self.sessions.session_status(&source.id)
            && (session.waiting.is_some()
                || matches!(
                    session.status,
                    SessionStatus::Working | SessionStatus::AwaitingInput
                )
                || session.running_subagents > 0
                || !session.background_tasks.is_empty())
        {
            return Err(failed(
                "This chat is still working. Wait for its turn, sub-agents and background tasks to finish, or stop them: they change the files a move would pack.",
            ));
        }
        let target = self
            .move_targets(&source)?
            .into_iter()
            .find(|target| target.device_id == p.to_device_id)
            .ok_or_else(|| {
                failed("That device's Zeron can't take a moved chat. Update it first.")
            })?;
        let Some(space_id) = target.space_id else {
            return Err(failed(target.reason.unwrap_or_default()));
        };
        let folder = source
            .work_path()
            .filter(|path| Path::new(path).is_dir())
            .ok_or_else(|| failed("This chat's folder is gone, so there is no code to move."))?
            .to_string();
        let title = source
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or("chat")
            .to_string();
        let staging = tempfile::Builder::new()
            .prefix("zeron-move-")
            .tempdir()
            .map_err(failed)?;
        let bundle = staging.path().join("work.bundle");
        let move_id = crate::new_id();
        let package = chat_move::pack(Path::new(&folder), &bundle, &move_id)
            .await
            .map_err(failed)?;
        let adopt = AdoptMovedChatParams {
            move_id: move_id.clone(),
            chat_id: p.chat_id,
            from_device_id: self.doc_host.device_id().to_string(),
            source_chat_id: source.id.clone(),
            source_title: title,
            space_id,
            package,
            packet: self
                .sessions
                .provider_switch_packet(&source.id)
                .unwrap_or_default(),
            from_harness: self.doc_host.harness_for(&source.id),
            from_model: source
                .config
                .as_ref()
                .and_then(|config| config.model.clone()),
            config: source.config.clone(),
            continuation: p.continuation,
        };
        bundles().insert(move_id.clone(), bundle);
        let reply = self
            .forward(
                &p.to_device_id,
                methods::ADOPT_MOVED_CHAT,
                serde_json::to_value(&adopt).map_err(failed)?,
            )
            .await;
        bundles().remove(&move_id);
        let RpcReply::Value(value) = reply? else {
            return Err(failed("That device answered the move with a stream."));
        };
        let chat: Chat = serde_json::from_value(value.clone()).map_err(failed)?;
        let note = format!(
            "Continued on {} › {}",
            target.name,
            chat.title.as_deref().unwrap_or("chat")
        );
        if let Err(err) = self.doc_host.open(&source.id).and_then(|handle| {
            Ok(handle.write_system_note(&crate::new_id(), &note, None, crate::now_ms())?)
        }) {
            tracing::warn!(chat = %source.id, error = %err, "move source note failed");
        }
        Ok(RpcReply::Value(value))
    }

    pub(super) async fn adopt_moved_chat(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: AdoptMovedChatParams = parse_params(params)?;
        if let Some(existing) = self.workspace.chat(&p.chat_id).map_err(failed)? {
            return RpcReply::value(&existing);
        }
        let space = self
            .workspace
            .space(&p.space_id)
            .map_err(failed)?
            .filter(|space| space.device_id == self.doc_host.device_id())
            .ok_or_else(|| failed("That project isn't on this device."))?;
        let repo = linked_worktree_root(Path::new(&space.path)).unwrap_or(space.path.clone());
        if p.package.bundle_bytes > chat_move::MAX_BUNDLE_BYTES {
            return Err(failed("The moved work is larger than a move carries."));
        }
        let staging = tempfile::Builder::new()
            .prefix("zeron-move-")
            .tempdir()
            .map_err(failed)?;
        let bundle = staging.path().join("work.bundle");
        let mut file = tokio::fs::File::create(&bundle).await.map_err(failed)?;
        let mut offset = 0u64;
        while offset < p.package.bundle_bytes {
            let reply = self
                .forward(
                    &p.from_device_id,
                    methods::READ_MOVE_BUNDLE,
                    serde_json::json!({ "moveId": p.move_id, "offset": offset }),
                )
                .await?;
            let data = match &reply {
                RpcReply::Value(value) => value["data"]
                    .as_str()
                    .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()),
                _ => None,
            }
            .filter(|data| !data.is_empty())
            .ok_or_else(|| failed("The other device stopped sending the work."))?;
            file.write_all(&data).await.map_err(failed)?;
            offset += data.len() as u64;
        }
        file.flush().await.map_err(failed)?;
        drop(file);
        let landed = chat_move::apply(&self.repos, Path::new(&repo), &bundle, &p.package)
            .await
            .map_err(failed)?;
        let place = HandoffPlace {
            cwd: Some(landed.path.clone()),
            branch: Some(landed.branch),
            checkout_id: landed.checkout_id,
            space_id: Some(space.id),
        };
        let adopted = self
            .doc_host
            .adopt_moved_chat(
                &p.chat_id,
                &p.source_chat_id,
                &p.source_title,
                p.from_harness,
                p.from_model,
                p.config,
                place,
                &p.packet,
                p.continuation.as_deref(),
            )
            .await;
        match adopted {
            Ok(chat) => RpcReply::value(&chat),
            Err(err) => {
                let _ = self
                    .repos
                    .delete_worktree(Path::new(&repo), Path::new(&landed.path))
                    .await;
                Err(failed(err))
            }
        }
    }

    pub(super) async fn read_move_bundle(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: ReadMoveBundleParams = parse_params(params)?;
        let bundle = bundles()
            .get(&p.move_id)
            .cloned()
            .ok_or_else(|| failed("That move is over."))?;
        let mut file = tokio::fs::File::open(&bundle).await.map_err(failed)?;
        file.seek(std::io::SeekFrom::Start(p.offset))
            .await
            .map_err(failed)?;
        let mut data = Vec::with_capacity(chat_move::BUNDLE_CHUNK_BYTES);
        file.take(chat_move::BUNDLE_CHUNK_BYTES as u64)
            .read_to_end(&mut data)
            .await
            .map_err(failed)?;
        RpcReply::value(&serde_json::json!({
            "data": base64::engine::general_purpose::STANDARD.encode(&data),
        }))
    }
}
