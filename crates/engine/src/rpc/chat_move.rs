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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestMoveChatParams {
    chat_id: String,
    run_secret: String,
    #[serde(default)]
    continuation: Option<String>,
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

    pub(super) async fn request_move_chat(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        use zeron_proto::handoff::{MOVE_QUESTION, MOVE_STAY};
        let p: RequestMoveChatParams = parse_params(params)?;
        if self
            .sessions
            .computer_run(&p.chat_id, &p.run_secret)
            .is_none()
        {
            return Err(failed("This chat has no live run to ask in."));
        }
        let chat = self
            .workspace
            .chat(&p.chat_id)
            .map_err(failed)?
            .ok_or_else(|| failed(format!("no such chat: {}", p.chat_id)))?;
        if self.sessions.agent_compact_waiting(&chat.id) {
            return Err(failed(
                "A compaction is queued for the end of this turn, and its continueWith would carry the work on here. Ask to move in a turn that queues none.",
            ));
        }
        if self.sessions.holds_background_work(&chat.id)
            || self.sessions.session_status(&chat.id).is_some_and(|session| {
                session.waiting.is_some()
                    || session.running_subagents > 0
                    || !session.background_tasks.is_empty()
            })
        {
            return Err(failed(
                "Sub-agents or background tasks of this chat are still running, and they change the files a move would pack. Wait for them or stop them, then ask again.",
            ));
        }
        let targets = self.move_targets(&chat)?;
        let ready: Vec<_> = targets
            .iter()
            .filter(|target| target.space_id.is_some())
            .collect();
        if ready.is_empty() {
            let reasons: std::collections::BTreeSet<&str> = targets
                .iter()
                .filter_map(|target| target.reason.as_deref())
                .collect();
            return Err(failed(if reasons.is_empty() {
                "No other device of the person's can take this chat.".to_string()
            } else {
                reasons.into_iter().collect::<Vec<_>>().join(" ")
            }));
        }
        let label = |target: &zeron_proto::handoff::MoveTarget| {
            if ready.iter().filter(|other| other.name == target.name).count() > 1 {
                let short: String = target.device_id.chars().take(6).collect();
                format!("{} ({short})", target.name)
            } else {
                target.name.clone()
            }
        };
        let mut options: Vec<String> = ready.iter().map(|target| label(target)).collect();
        options.push(MOVE_STAY.to_string());
        let question: zeron_proto::UserInputQuestion = serde_json::from_value(serde_json::json!({
            "id": "device",
            "header": "Move chat",
            "question": MOVE_QUESTION,
            "options": options,
        }))
        .map_err(failed)?;
        let request_id = crate::new_id();
        let answers = self
            .sessions
            .raise_input(&chat.id, &request_id, vec![question])
            .map_err(failed)?;
        let asked = tokio::time::timeout(ASK_USER_WAIT, answers).await;
        let timed_out = asked.is_err();
        if timed_out {
            self.sessions.settle_input(&chat.id, &request_id);
        }
        let said = asked
            .ok()
            .and_then(Result::ok)
            .and_then(|answers| answers.into_iter().next())
            .and_then(|answer| answer.labels.into_iter().next());
        let Some(target) = ready
            .iter()
            .find(|target| said.as_deref() == Some(label(target).as_str()))
        else {
            return RpcReply::value(&serde_json::json!({
                "accepted": false,
                "said": said.filter(|said| said != MOVE_STAY),
                "timedOut": timed_out,
            }));
        };
        let target = (*target).clone();
        let after_user = self.doc_host.last_user_entry(&chat.id).map_err(failed)?;
        let token = self.sessions.arm_move(&chat.id);
        let reply = serde_json::json!({ "accepted": true, "device": target.name });
        let rpc = self.clone();
        self.doc_host.spawn_worker(async move {
            rpc.run_armed_move(chat.id, token, target, after_user, p.continuation)
                .await;
        });
        RpcReply::value(&reply)
    }

    async fn run_armed_move(
        self,
        chat_id: String,
        token: String,
        target: zeron_proto::handoff::MoveTarget,
        after_user: Option<String>,
        continuation: Option<String>,
    ) {
        let mut sessions = self.sessions.watch_sessions();
        loop {
            sessions.borrow_and_update();
            if !self.sessions.move_armed(&chat_id, &token) {
                return;
            }
            if !self.sessions.turn_in_flight(&chat_id) {
                break;
            }
            if sessions.changed().await.is_err() {
                return;
            }
        }
        if !self.sessions.take_armed_move(&chat_id, &token) {
            return;
        }
        let moved = match self
            .doc_host
            .since_user(&chat_id, after_user.as_deref())
            .await
        {
            Ok(crate::doc_host::Since::Quiet)
                if self.sessions.agent_compact_waiting(&chat_id) =>
            {
                Err("this turn also queued a compaction".to_string())
            }
            Ok(crate::doc_host::Since::Quiet) => self
                .move_chat(serde_json::json!({
                    "sourceChatId": chat_id,
                    "chatId": crate::new_id(),
                    "toDeviceId": target.device_id,
                    "continuation": continuation,
                }))
                .await
                .map(drop)
                .map_err(|err| match err {
                    RpcError::Failed(message) => message,
                    other => other.to_string(),
                }),
            Ok(_) => Err("a newer message reached this chat".to_string()),
            Err(err) => Err(err.to_string()),
        };
        let Err(err) = moved else {
            return;
        };
        let note = zeron_proto::handoff::move_failed_message(&target.name, &err);
        if let Err(err) = self.doc_host.open(&chat_id).and_then(|handle| {
            Ok(handle.write_system_note(&crate::new_id(), &note, None, crate::now_ms())?)
        }) {
            tracing::warn!(chat = %chat_id, error = %err, "move failure note failed");
        }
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
