use std::path::Path;

use serde::Serialize;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use zeron_proto::{Chat, ChatConfig, ChatMove, ChatMoveState, HarnessId, SessionStatus};

use super::*;
use crate::chat_move::{self, WorkPackage};
use crate::sessions::ChatMoveNote;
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

const MOVE_RETRY: Duration = Duration::from_secs(30);

fn failed(err: impl std::fmt::Display) -> RpcError {
    RpcError::Failed(err.to_string())
}

// Process-wide: the app's and each peer's connections are served by separate EngineRpc values.
static BUNDLES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Bundle>>> =
    std::sync::LazyLock::new(Default::default);

pub(super) struct Bundle {
    pub(super) path: std::path::PathBuf,
    pub(super) read_to: u64,
    pub(super) read_at: tokio::time::Instant,
    pub(super) chat: Option<String>,
    pub(super) size: u64,
}

impl Bundle {
    pub(super) fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            read_to: 0,
            read_at: tokio::time::Instant::now(),
            chat: None,
            size: 0,
        }
    }
}

pub(super) fn bundles() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, Bundle>>
{
    BUNDLES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

static LANDING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

struct Landing(String);

impl Landing {
    fn claim(chat_id: &str) -> Option<Self> {
        LANDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(chat_id.to_string())
            .then(|| Self(chat_id.to_string()))
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        LANDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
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
            || self
                .sessions
                .session_status(&chat.id)
                .is_some_and(|session| {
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
        let ready: Vec<_> = targets.iter().filter(|target| target.ready()).collect();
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
            if ready
                .iter()
                .filter(|other| other.name == target.name)
                .count()
                > 1
            {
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
        let pending = ChatMove {
            state: ChatMoveState::Pending,
            device_id: target.device_id,
            device: target.name.clone(),
            chat_id: crate::new_id(),
            error: None,
        };
        let move_id = pending.chat_id.clone();
        self.sessions.note_chat_move(
            &chat.id,
            ChatMoveNote {
                move_id: move_id.clone(),
                continuation: p.continuation,
                after_user,
                moving: false,
                sent: false,
            },
        );
        self.workspace
            .set_chat_move(&chat.id, Some(&pending))
            .map_err(failed)?;
        let rpc = self.clone();
        self.doc_host.spawn_worker(async move {
            rpc.settle_move(chat.id, move_id).await;
        });
        RpcReply::value(&serde_json::json!({ "accepted": true, "device": target.name }))
    }

    fn end_move(&self, chat_id: &str, moved: Option<&ChatMove>) {
        self.sessions.drop_chat_move(chat_id, false);
        if let Err(err) = self.workspace.set_chat_move(chat_id, moved) {
            tracing::warn!(chat = %chat_id, error = %err, "chat move state not written");
        }
    }

    fn note_in_chat(&self, chat_id: &str, note: &str) {
        if let Err(err) = self.doc_host.open(chat_id).and_then(|handle| {
            Ok(handle.write_system_note(&crate::new_id(), note, None, crate::now_ms())?)
        }) {
            tracing::warn!(chat = %chat_id, error = %err, "chat move note failed");
        }
    }

    async fn settle_move(self, chat_id: String, move_id: String) {
        let armed = |rpc: &Self| {
            rpc.sessions
                .chat_move_note(&chat_id)
                .filter(|note| note.move_id == move_id && !note.moving)
        };
        let mut sessions = self.sessions.watch_sessions();
        loop {
            sessions.borrow_and_update();
            if armed(&self).is_none() {
                return;
            }
            // A stop cuts the turn short: the next engine resumes it, and this move after it.
            if self.sessions.shutting_down() {
                return;
            }
            if !self.sessions.turn_in_flight(&chat_id) && !self.sessions.is_reviving(&chat_id) {
                break;
            }
            if sessions.changed().await.is_err() {
                return;
            }
        }
        let Some(note) = armed(&self) else {
            return;
        };
        let pending = self
            .workspace
            .chat(&chat_id)
            .ok()
            .flatten()
            .and_then(|chat| chat.moved)
            .filter(|moved| moved.state == ChatMoveState::Pending && moved.chat_id == move_id);
        let Some(pending) = pending else {
            self.sessions.drop_chat_move(&chat_id, false);
            return;
        };
        let device = pending.device.clone();
        let refused = match self
            .doc_host
            .since_user(&chat_id, note.after_user.as_deref())
            .await
        {
            Ok(crate::doc_host::Since::Quiet) if self.sessions.agent_compact_waiting(&chat_id) => {
                Some("this turn also queued a compaction".to_string())
            }
            Ok(crate::doc_host::Since::Quiet) => self
                .depart(&chat_id, pending, note.continuation)
                .await
                .err()
                .filter(|_| armed(&self).is_some())
                .map(|err| match err {
                    RpcError::Failed(message) => message,
                    other => other.to_string(),
                }),
            Ok(_) => Some("a newer message reached this chat".to_string()),
            Err(err) => Some(err.to_string()),
        };
        if let Some(why) = refused {
            self.end_move(&chat_id, None);
            self.note_in_chat(
                &chat_id,
                &zeron_proto::handoff::move_failed_message(&device, &why),
            );
        }
    }

    async fn depart(
        &self,
        chat_id: &str,
        mut moved: ChatMove,
        continuation: Option<String>,
    ) -> Result<Chat, RpcError> {
        moved.state = ChatMoveState::Moving;
        moved.error = None;
        let before = self.sessions.chat_move_note(chat_id);
        self.sessions.note_chat_move(
            chat_id,
            ChatMoveNote {
                move_id: moved.chat_id.clone(),
                continuation,
                after_user: None,
                moving: true,
                sent: false,
            },
        );
        if let Err(err) = self.doc_host.close_for_move(chat_id, &moved).await {
            match before {
                Some(note) => self.sessions.note_chat_move(chat_id, note),
                None => {
                    self.sessions.drop_chat_move(chat_id, false);
                }
            }
            return Err(failed(err));
        }
        let outcome = self.try_finish_move(chat_id, &moved, true).await;
        if let Err(err @ (RpcError::Transport(_) | RpcError::Closed)) = &outcome {
            let message = format!(
                "{} stopped answering mid-move ({err}). Zeron keeps trying, and this chat stays closed until it knows.",
                moved.device
            );
            self.retry_move(chat_id.to_string(), moved, MOVE_RETRY);
            return Err(failed(message));
        }
        outcome
    }

    fn retry_move(&self, chat_id: String, moved: ChatMove, mut wait: Duration) {
        let rpc = self.clone();
        self.doc_host.spawn_worker(async move {
            loop {
                tokio::time::sleep(wait).await;
                wait = MOVE_RETRY;
                let certain = rpc
                    .sessions
                    .chat_move_note(&chat_id)
                    .is_some_and(|note| !note.sent);
                match rpc.try_finish_move(&chat_id, &moved, certain).await {
                    Err(RpcError::Transport(_) | RpcError::Closed) => {}
                    Err(_) if !certain => {}
                    _ => return,
                }
            }
        });
    }

    async fn bot_follows(&self, chat_id: &str, to: &str) {
        let own = self.doc_host.device_id();
        let Some(bot) = self
            .workspace
            .chat(chat_id)
            .ok()
            .flatten()
            .and_then(|chat| {
                self.workspace
                    .read_bots()
                    .ok()?
                    .into_iter()
                    .find(|bot| bot.owns(&chat) && bot.lives_on(own))
            })
        else {
            return;
        };
        let (rpc, to, id) = (self.clone(), to.to_owned(), bot.profile.id.clone());
        if let Err(err) =
            super::work::fresh(async move { rpc.carry_bot(&bot, &to, false).await }).await
        {
            tracing::warn!(bot = %id, error = %err, "a Bot's memory and schedules didn't follow its moved chat");
        }
    }

    async fn try_finish_move(
        &self,
        chat_id: &str,
        moved: &ChatMove,
        certain: bool,
    ) -> Result<Chat, RpcError> {
        let outcome = match self.workspace.chat(&moved.chat_id).map_err(failed)? {
            Some(chat) => Ok(chat),
            None => Box::pin(self.carry_chat(chat_id, moved)).await,
        };
        match &outcome {
            Ok(chat) => {
                self.end_move(
                    chat_id,
                    Some(&ChatMove {
                        state: ChatMoveState::Moved,
                        ..moved.clone()
                    }),
                );
                self.note_in_chat(
                    chat_id,
                    &format!(
                        "Continued on {} › {}",
                        moved.device,
                        chat.title.as_deref().unwrap_or("chat")
                    ),
                );
                self.bot_follows(chat_id, &moved.device_id).await;
            }
            Err(RpcError::Transport(_) | RpcError::Closed) => {}
            Err(err) if certain => {
                let error = match err {
                    RpcError::Failed(message) => message.clone(),
                    other => other.to_string(),
                };
                self.end_move(
                    chat_id,
                    Some(&ChatMove {
                        state: ChatMoveState::Failed,
                        error: Some(error),
                        ..moved.clone()
                    }),
                );
            }
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "chat move still unknown");
            }
        }
        outcome
    }

    pub(crate) fn resume_chat_moves(&self) {
        if !self.sessions.resume_chat_moves_once() {
            return;
        }
        for (chat_id, note) in self.sessions.chat_move_notes() {
            let moved = self
                .workspace
                .chat(&chat_id)
                .ok()
                .flatten()
                .and_then(|chat| chat.moved)
                .filter(|moved| moved.chat_id == note.move_id);
            match moved {
                Some(moved) if moved.state == ChatMoveState::Pending => {
                    let move_id = note.move_id.clone();
                    self.sessions.note_chat_move(
                        &chat_id,
                        ChatMoveNote {
                            moving: false,
                            sent: false,
                            ..note
                        },
                    );
                    let rpc = self.clone();
                    self.doc_host.spawn_worker(async move {
                        rpc.settle_move(chat_id, move_id).await;
                    });
                }
                Some(moved) if moved.state == ChatMoveState::Moving => {
                    self.retry_move(chat_id, moved, Duration::ZERO);
                }
                _ => {
                    self.sessions.drop_chat_move(&chat_id, false);
                }
            }
        }
    }

    pub(super) fn cancel_move_chat(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: MoveChatTargetsParams = parse_params(params)?;
        let chat = self
            .workspace
            .chat(&p.chat_id)
            .map_err(failed)?
            .filter(|chat| chat.device_id == self.doc_host.device_id())
            .ok_or_else(|| failed("This device doesn't run that chat."))?;
        if let Some(moved) = zeron_proto::handoff::move_closes(&chat) {
            return Err(failed(zeron_proto::handoff::move_refusal(moved)));
        }
        if chat.moved.is_some() {
            self.end_move(&chat.id, None);
        }
        RpcReply::value(&serde_json::json!({}))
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
        if let Some(moved) = zeron_proto::handoff::move_closes(&source) {
            return Err(failed(zeron_proto::handoff::move_refusal(moved)));
        }
        let target = self
            .move_targets(&source)?
            .into_iter()
            .find(|target| target.device_id == p.to_device_id)
            .ok_or_else(|| {
                failed("That device's Zeron can't take a moved chat. Update it first.")
            })?;
        if !target.ready() {
            return Err(failed(target.reason.unwrap_or_default()));
        }
        let moving = ChatMove {
            state: ChatMoveState::Moving,
            device_id: target.device_id,
            device: target.name,
            chat_id: p.chat_id,
            error: None,
        };
        // Boxed: inline, this future overflows the RPC dispatcher's stack in debug builds.
        let chat = Box::pin(self.depart(&source.id, moving, p.continuation)).await?;
        RpcReply::value(&chat)
    }

    async fn carry_chat(&self, chat_id: &str, moved: &ChatMove) -> Result<Chat, RpcError> {
        let source = self
            .workspace
            .chat(chat_id)
            .map_err(failed)?
            .ok_or_else(|| failed("This chat is gone."))?;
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
        let open = Chat {
            moved: None,
            ..source.clone()
        };
        let target = self
            .move_targets(&open)?
            .into_iter()
            .find(|target| target.device_id == moved.device_id)
            .filter(|target| target.ready())
            .ok_or_else(|| failed(format!("{} can no longer take this chat.", moved.device)))?;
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
        let (space_id, haves) = {
            let rpc = self.clone();
            let device = moved.device_id.clone();
            let cwd = std::path::PathBuf::from(&folder);
            let known = target.space_id;
            super::work::fresh(async move { rpc.move_place(&device, &cwd, known).await }).await?
        };
        let package = chat_move::pack(
            Path::new(&folder),
            &bundle,
            &move_id,
            haves.as_deref(),
            chat_move::MAX_BUNDLE_BYTES,
        )
        .await
        .map_err(failed)?;
        let note = self.sessions.chat_move_note(chat_id);
        let adopt = AdoptMovedChatParams {
            move_id: move_id.clone(),
            chat_id: moved.chat_id.clone(),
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
            continuation: note.as_ref().and_then(|note| note.continuation.clone()),
        };
        if let Some(note) = note {
            self.sessions
                .note_chat_move(chat_id, ChatMoveNote { sent: true, ..note });
        }
        bundles().insert(move_id.clone(), Bundle::new(bundle));
        let reply = self
            .forward(
                &moved.device_id,
                methods::ADOPT_MOVED_CHAT,
                serde_json::to_value(&adopt).map_err(failed)?,
            )
            .await;
        bundles().remove(&move_id);
        let reply =
            reply.map_err(|err| self.called_back(err, &moved.device_id, "Try again in a minute."));
        let RpcReply::Value(value) = reply? else {
            return Err(failed("That device answered the move with a stream."));
        };
        serde_json::from_value(value).map_err(failed)
    }

    pub(super) async fn adopt_moved_chat(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: AdoptMovedChatParams = parse_params(params)?;
        if let Some(existing) = self.workspace.chat(&p.chat_id).map_err(failed)? {
            return RpcReply::value(&existing);
        }
        if let Some(why) = self.work_refused() {
            return Err(RpcError::Failed(why));
        }
        let _landing = Landing::claim(&p.chat_id)
            .ok_or_else(|| failed("That move is still landing on this device."))?;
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
        self.pull_bundle(
            &p.from_device_id,
            &p.move_id,
            p.package.bundle_bytes,
            &bundle,
        )
        .await?;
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
            .map(|bundle| bundle.path.clone())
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
        if let Some(bundle) = bundles().get_mut(&p.move_id) {
            // Pieces are asked for a few at once, and one again after a cut.
            bundle.read_to = bundle.read_to.max(p.offset + data.len() as u64);
            bundle.read_at = tokio::time::Instant::now();
        }
        RpcReply::value(&serde_json::json!({
            "data": base64::engine::general_purpose::STANDARD.encode(&data),
        }))
    }
}
