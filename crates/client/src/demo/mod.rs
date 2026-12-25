//! Demo mode: a fully offline, deterministic workspace with an in-process
//! simulated host.
//!
//! Nothing here short-circuits the client: the dataset lives in a real
//! [`RegistryDoc`] (local-only, like an edge-less engine: writes fold straight
//! into its rows, with no room to ack them) and real [`SessionDoc`]s. The viewer side writes
//! commands and queue rows exactly as in live mode; [`DemoHost`] plays the
//! engine — adopting commands (writing the user entry under the client-minted
//! id), streaming replies through `SegmentWriter`, flipping session status
//! rows, draining the queue, and answering relay RPCs.

mod claude;
mod composer;
mod control;
pub(crate) mod files;
mod fixtures;
mod git;
mod png;
mod review;
mod settings;
mod tasks;
mod terminals;
mod terminal;
mod tools;
mod transcripts;
mod pages;
pub(crate) mod plugins;
mod visuals;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use chrono::Utc;
use tokio_util::sync::CancellationToken;
use zeron_doc::{
    MessagePart, MessageRole, MessageStatus, QueueDeliveryGate, SegmentWriter,
    SessionCommandPayload, SessionCommandStatus, SessionDoc, SessionMessageEntry,
};
use zeron_proto::computer::cards::{COMPUTER_DESKTOP_REVOKED_NOTE, ConsentOutcome, RevokeSource};
use zeron_proto::control::ControlState;
use zeron_proto::fold::fold;
use zeron_proto::{Chat, FolderEntry, FolderListing, RepoRef, Session, SessionStatus};

use crate::catalog::{self, HarnessInfo, ModelInfo};
use crate::client::ClientInner;
use crate::config::{DemoOptions, StreamSpeed};
use crate::error::{ClientError, Result};
use crate::rpc::ProgressFn;
use crate::session::SessionCore;
use crate::{lock, now_ms};

use transcripts::Step;

const ADOPT_DELAY: Duration = Duration::from_millis(180);
const HEARTBEAT: Duration = Duration::from_secs(10);
const LEASE_MS: i64 = 60_000;
const DEMO_TOKEN_RATE: u32 = 58;
const COMPUTER_CHAT: &str = "chat-computer";
const ERRORED_CHAT: &str = "chat-errored";
const DEMO_SKILL_PATH: &str = "/Users/dev/.claude/skills/review/SKILL.md";
const DEMO_SKILL_MD: &str = "---\nname: review\ndescription: Review the current diff before it merges.\n---\n\n# Review\n\n1. Read the diff against `main`.\n2. Flag behavior changes without a test.\n3. Report findings as `file:line` with a one-line fix.\n";

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

struct Lease {
    lease_id: String,
    expires_at_ms: i64,
}

pub(crate) struct DemoHost {
    options: DemoOptions,
    client: Weak<ClientInner>,
    refs: Mutex<HashMap<String, Vec<RepoRef>>>,
    turns: Mutex<HashMap<String, (u64, CancellationToken)>>,
    turn_seq: AtomicU64,
    turn_gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    processed: Mutex<HashSet<String>>,
    leases: Mutex<HashMap<String, Lease>>,
    uploads: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    reply_forks: Mutex<HashMap<String, Vec<SessionMessageEntry>>>,
    rng: Mutex<Rng>,
    cancel: Mutex<Option<CancellationToken>>,
    git: Mutex<git::GitDemo>,
    settings: Mutex<settings::HostSettings>,
    host_terminals: Mutex<terminals::HostTerminals>,
    computer_stopped: Mutex<HashSet<String>>,
    control: Mutex<HashMap<String, Vec<zeron_proto::control::ControlSession>>>,
    page_reads: Mutex<HashMap<String, u32>>,
    claude_settings: Mutex<serde_json::Map<String, serde_json::Value>>,
    claude_failed: Mutex<HashSet<String>>,
    terminals: terminal::DemoTerminals,
    forks: Mutex<HashMap<String, String>>,
}

fn doc_err(err: zeron_doc::DocError) -> ClientError {
    ClientError::Internal(err.to_string())
}

impl DemoHost {
    pub(crate) fn new(client: &Arc<ClientInner>, options: DemoOptions) -> Arc<Self> {
        Arc::new(Self {
            options,
            client: Arc::downgrade(client),
            refs: Mutex::new(HashMap::new()),
            turns: Mutex::new(HashMap::new()),
            turn_seq: AtomicU64::new(1),
            turn_gates: Mutex::new(HashMap::new()),
            processed: Mutex::new(HashSet::new()),
            leases: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            reply_forks: Mutex::new(HashMap::new()),
            rng: Mutex::new(Rng(0x9e37_79b9_7f4a_7c15)),
            cancel: Mutex::new(None),
            git: Mutex::new(git::GitDemo::new()),
            settings: Mutex::new(settings::HostSettings::new()),
            host_terminals: Mutex::new(terminals::HostTerminals::new(now_ms())),
            computer_stopped: Mutex::new(HashSet::new()),
            control: Mutex::new(HashMap::new()),
            page_reads: Mutex::new(HashMap::new()),
            claude_settings: Mutex::new(claude::default_settings()),
            claude_failed: Mutex::new(HashSet::new()),
            terminals: terminal::DemoTerminals::default(),
            forks: Mutex::new(HashMap::new()),
        })
    }

    fn client(&self) -> Result<Arc<ClientInner>> {
        self.client.upgrade().ok_or(ClientError::Closed)
    }

    pub(crate) fn seed(&self, client: &Arc<ClientInner>) -> Result<()> {
        let seeded = client
            .workspace
            .mutate(|doc| {
                fixtures::seed(
                    doc,
                    self.options.fixture,
                    self.options.computer_still,
                    &client.config.device_id,
                    &client.config.device_name,
                )
            })
            .map_err(doc_err)?;
        for status in seeded.change_requests {
            client.workspace.put_change_request(status);
        }
        for (device, limits) in seeded.limits {
            client.workspace.put_limits(device, limits);
        }
        for (device, days) in fixtures::SETTLE_DAYS {
            client.workspace.put_settle_days(device, days);
        }
        if let Some(held) = composer::background_session("chat-home") {
            let idle = Session {
                status: SessionStatus::Idle,
                held_by_subagents: false,
                ..held.clone()
            };
            let veil = Session {
                chat_id: "chat-veil".into(),
                ..held
            };
            client
                .workspace
                .put_host_sessions(fixtures::MAC, vec![idle, veil]);
        }
        self.beat_presence(client);
        Ok(())
    }

    fn beat_presence(&self, client: &ClientInner) {
        let now = now_ms();
        for device in fixtures::ONLINE {
            client.workspace.set_presence(device, now);
        }
    }

    pub(crate) fn start(self: &Arc<Self>, client: &Arc<ClientInner>, cancel: CancellationToken) {
        *lock(&self.cancel) = Some(cancel.clone());
        let host = Arc::downgrade(self);
        let weak = Arc::downgrade(client);
        crate::runtime::shared().spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(HEARTBEAT) => {}
                }
                let (Some(host), Some(client)) = (host.upgrade(), weak.upgrade()) else {
                    return;
                };
                host.beat_presence(&client);
                let (state, _) = client.workspace.state();
                let live: Vec<Session> = state
                    .sessions
                    .iter()
                    .filter(|s| {
                        matches!(
                            s.status,
                            SessionStatus::Working | SessionStatus::AwaitingInput
                        ) || s.waiting.is_some()
                    })
                    .cloned()
                    .collect();
                if !live.is_empty() {
                    let _ = client.registry_write(|doc| {
                        for mut session in live {
                            session.updated_at = Utc::now();
                            doc.upsert_session(&session)?;
                        }
                        Ok(())
                    });
                } else {
                    client.recompute_workspace();
                }
            }
        });
    }

    pub(crate) fn stop(&self) {
        for (_, (_, token)) in lock(&self.turns).drain() {
            token.cancel();
        }
    }

    fn cancel_token(&self) -> CancellationToken {
        lock(&self.cancel).clone().unwrap_or_default()
    }

    pub(crate) fn prediction(
        &self,
        chat_id: &str,
    ) -> Option<zeron_proto::prediction::ComposerPrediction> {
        composer::prediction(chat_id)
    }

    pub(crate) fn background_session(&self, chat_id: &str) -> Option<Session> {
        composer::background_session(chat_id)
    }

    pub(crate) fn subagent_transcript(&self, doc_id: &str) -> Vec<zeron_doc::SessionMessageEntry> {
        composer::subagent_transcript(doc_id)
    }

    pub(crate) fn shell_output(&self, task_id: &str) -> Vec<String> {
        composer::shell_output(task_id)
    }

    fn host_of(&self, client: &ClientInner, chat_id: &str) -> String {
        client
            .workspace
            .chat(chat_id)
            .map(|c| c.device_id)
            .unwrap_or_else(|| fixtures::MAC.to_owned())
    }

    fn host_online(&self, client: &ClientInner, device_id: &str) -> bool {
        crate::workspace::device_online(
            device_id,
            &client.workspace.presence(),
            &client.config.device_id,
            now_ms(),
        )
    }

    pub(crate) fn session_doc(&self, chat_id: &str) -> Result<SessionDoc> {
        let client = self.client()?;
        let doc = SessionDoc::init(chat_id).map_err(doc_err)?;
        let host = self.host_of(&client, chat_id);
        let chat = client.workspace.chat(chat_id);
        let last = chat
            .as_ref()
            .and_then(|c| c.last_message_at)
            .map_or_else(now_ms, |t| t.timestamp_millis());
        let forked = lock(&self.reply_forks).get(chat_id).cloned();
        let fork_of = lock(&self.forks).get(chat_id).cloned();
        let entries = match (forked, chat_id, self.options.transcript_scale.turns()) {
            (Some(forked), _, _) => forked,
            _ if fork_of.is_some() => {
                let source = fork_of.unwrap_or_default();
                let mut entries = transcripts::fixture(&source, &host, last);
                while entries.last().is_some_and(|e| {
                    e.role != MessageRole::Assistant || e.status != Some(MessageStatus::Complete)
                }) {
                    entries.pop();
                }
                entries
            }
            (None, "chat-veil", Some(turns)) => {
                transcripts::synthetic(turns, &host, now_ms() - turns as i64 * 60_000)
            }
            (None, _, _) => transcripts::fixture(chat_id, &host, last),
        };
        for entry in &entries {
            doc.push_message(entry).map_err(doc_err)?;
        }
        composer::seed_meta(chat_id, &doc, now_ms()).map_err(doc_err)?;
        Ok(doc)
    }

    fn search_threads(&self, params: &serde_json::Value) -> Result<serde_json::Value> {
        let list = |key: &str| -> Vec<String> {
            serde_json::from_value(params[key].clone()).unwrap_or_default()
        };
        let terms: Vec<String> = list("terms").iter().map(|term| fold(term)).collect();
        let has = |text: &str| terms.iter().any(|term| fold(text).contains(term.as_str()));
        let mut threads = Vec::new();
        for chat_id in list("chatIds") {
            let doc = self.session_doc(&chat_id)?;
            let mut prose = zeron_doc::transcript_prose(doc.doc());
            prose.retain(|entry| has(&entry.text));
            let Some(last) = prose.last() else { continue };
            let line = last.text.lines().find(|line| has(line)).unwrap_or_default();
            let matched: Vec<&String> = terms
                .iter()
                .filter(|term| prose.iter().any(|entry| fold(&entry.text).contains(term.as_str())))
                .collect();
            threads.push(serde_json::json!({
                "chatId": chat_id,
                "matched": matched,
                "hitCount": prose.len(),
                "hits": [{
                    "entryId": last.id, "role": last.role, "createdAt": last.created_at,
                    "snippet": line.chars().take(240).collect::<String>(),
                }],
            }));
        }
        Ok(serde_json::json!({ "threads": threads }))
    }

    pub(crate) fn session_opened(self: &Arc<Self>, core: &Arc<SessionCore>) {
        let snapshot = core.snapshot();
        let Some(last) = snapshot
            .entries
            .get(..snapshot.transcript_len)
            .and_then(|e| e.last())
        else {
            return;
        };
        if !last.is_streaming()
            || [tools::CHAT, tools::READS].contains(&core.chat_id.as_str())
            || lock(&self.turns).contains_key(&core.chat_id)
        {
            return;
        }
        let steps = vec![Step::Text(transcripts::VEIL_LIVE_REST.to_owned())];
        let written = last.message.parts.clone();
        let index = core
            .doc()
            .doc()
            .get_list("messages")
            .len()
            .saturating_sub(1);
        self.spawn_turn(core.chat_id.clone(), None, steps, Some((index, written)));
    }

    pub(crate) fn on_command(self: &Arc<Self>, chat_id: &str) {
        let host = self.clone();
        let chat_id = chat_id.to_owned();
        let cancel = self.cancel_token();
        crate::runtime::shared().spawn(async move {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(ADOPT_DELAY) => {}
            }
            host.drain(&chat_id);
        });
    }

    pub(crate) fn network_recovered(self: &Arc<Self>) {
        let Ok(client) = self.client() else { return };
        let (state, _) = client.workspace.state();
        for chat in &state.chats {
            if client.session_core(&chat.id).is_some() {
                self.on_command(&chat.id);
            }
        }
    }

    fn drain(self: &Arc<Self>, chat_id: &str) {
        let Ok(client) = self.client() else { return };
        if !client.network_online() {
            return;
        }
        let host = self.host_of(&client, chat_id);
        if !self.host_online(&client, &host) {
            return;
        }
        let Some(core) = client.session_core(chat_id) else {
            return;
        };
        let commands = core.doc().read_commands().unwrap_or_default();
        for command in commands {
            if command.status != SessionCommandStatus::Pending
                || !lock(&self.processed).insert(command.id.clone())
            {
                continue;
            }
            let _ = core.write(|doc| {
                doc.set_command_status(&command.id, SessionCommandStatus::Applied, None)
            });
            match command.payload {
                SessionCommandPayload::Run {
                    request,
                    message_id,
                } if request.prompt.contains("pending://") => {
                    let this = self.clone();
                    let chat = chat_id.to_owned();
                    let issued_by = command.issued_by.clone();
                    let core = core.clone();
                    crate::runtime::shared().spawn(async move {
                        const STEPS: u32 = 24;
                        for i in 1..=STEPS {
                            core.set_transfer_progress(Some(i as f64 / STEPS as f64));
                            tokio::time::sleep(Duration::from_millis(110)).await;
                        }
                        core.set_transfer_progress(None);
                        let Ok(client) = this.client() else { return };
                        let host = this.host_of(&client, &chat);
                        let prompt = this.adopt_attachments(&client, &host, &request.prompt);
                        let steps = this.reply_for(&prompt);
                        this.spawn_turn(chat, Some((message_id, prompt, issued_by)), steps, None);
                    });
                }
                SessionCommandPayload::Run {
                    request,
                    message_id,
                } => {
                    let prompt = self.adopt_attachments(&client, &host, &request.prompt);
                    let steps = self.reply_for(&prompt);
                    self.spawn_turn(
                        chat_id.to_owned(),
                        Some((message_id, prompt, command.issued_by.clone())),
                        steps,
                        None,
                    );
                }
                SessionCommandPayload::Steer { prompt, message_id } => {
                    let prompt = self.adopt_attachments(&client, &host, &prompt);
                    let steps = self.reply_for(&prompt);
                    let id = message_id.unwrap_or_else(crate::new_id);
                    self.spawn_turn(
                        chat_id.to_owned(),
                        Some((id, prompt, command.issued_by.clone())),
                        steps,
                        None,
                    );
                }
                SessionCommandPayload::Interrupt { .. } => {
                    if let Some((_, token)) = lock(&self.turns).remove(chat_id) {
                        token.cancel();
                    } else {
                        self.set_status(&client, chat_id, SessionStatus::Idle, None);
                    }
                }
                SessionCommandPayload::RespondInput {
                    request_id,
                    answers,
                } => {
                    let consent = core.snapshot().transcript().iter().any(|entry| {
                        entry.message.parts.iter().any(|part| {
                            matches!(part, MessagePart::Input { request_id: rid, questions, .. }
                                if *rid == request_id && questions.iter().any(|q| q.is_consent()))
                        })
                    });
                    let _ =
                        core.write(|doc| doc.resolve_input(&request_id, Some(&answers), now_ms()));
                    self.control_answered(&core, &request_id);
                    if answers.is_empty() {
                        self.set_status(&client, chat_id, SessionStatus::Idle, None);
                    } else {
                        let steps = if consent {
                            let outcome =
                                zeron_proto::computer::cards::consent_outcome(true, Some(&answers));
                            match outcome {
                                Some(ConsentOutcome::Allowed | ConsentOutcome::AlwaysAllowed)
                                    if chat_id == control::CHAT =>
                                {
                                    control::run()
                                }
                                _ => transcripts::consent_answered(outcome),
                            }
                        } else if asks_again(&core) {
                            transcripts::asking("")
                        } else {
                            let labels: Vec<String> =
                                answers.into_iter().flat_map(|a| a.labels).collect();
                            transcripts::answered(&labels)
                        };
                        self.spawn_turn(chat_id.to_owned(), None, steps, None);
                    }
                }
            }
        }
        // A row that says so waits on an upload that never ends, as on a weak signal.
        for row in core.doc().read_queue().unwrap_or_default() {
            if row.text.contains("?upload") && !row.awaiting_files {
                let _ = core.write(|doc| doc.set_queued_awaiting_files(&row.id, true));
            }
        }
        if !lock(&self.turns).contains_key(chat_id) {
            self.drain_queue(chat_id);
        }
    }

    fn reply_for(&self, prompt: &str) -> Vec<Step> {
        if prompt.contains("?ask") {
            transcripts::asking(prompt)
        } else if prompt.contains("?signin") {
            control::sign_in()
        } else if prompt.contains("?visual") {
            transcripts::drawing()
        } else {
            transcripts::reply(prompt, self.options.long_reply)
        }
    }

    fn adopt_attachments(&self, client: &ClientInner, host: &str, prompt: &str) -> String {
        let mut out = prompt.to_owned();
        for line in prompt.lines() {
            let Some(reference) = line.trim().strip_prefix("- ") else {
                continue;
            };
            let Some((upload_id, name)) = crate::attachments::parse_pending_ref(reference) else {
                continue;
            };
            let path = format!("/Users/dev/.zeron/uploads/{upload_id}-{name}");
            if let Some(bytes) = client.attachment_cache.get(host, reference) {
                lock(&self.uploads).insert(path.clone(), bytes.clone());
                client.attachment_cache.put(host, &path, bytes);
            }
            out = out.replace(reference, &path);
        }
        out
    }

    fn drain_queue(self: &Arc<Self>, chat_id: &str) {
        let Ok(client) = self.client() else { return };
        let Some(core) = client.session_core(chat_id) else {
            return;
        };
        let Ok(Some(item)) = core.write(|doc| doc.take_queue_head()) else {
            return;
        };
        let host = self.host_of(&client, chat_id);
        let text = if item.attachments.is_empty()
            || item.text.contains(crate::attachments::ATTACHMENT_MARKER)
        {
            item.text.clone()
        } else {
            crate::attachments::with_attachments(&item.text, &item.attachments)
        };
        let prompt = self.adopt_attachments(&client, &host, &text);
        let steps = self.reply_for(&prompt);
        self.spawn_turn(
            chat_id.to_owned(),
            Some((item.id, prompt, item.issued_by)),
            steps,
            None,
        );
    }

    fn set_status(
        &self,
        client: &Arc<ClientInner>,
        chat_id: &str,
        status: SessionStatus,
        completed: Option<&str>,
    ) {
        let host = self.host_of(client, chat_id);
        let now = Utc::now();
        let started = client
            .workspace
            .state()
            .0
            .sessions
            .iter()
            .find(|s| s.chat_id == chat_id)
            .and_then(|s| s.started_at);
        let _ = client.registry_write(|doc| {
            doc.upsert_session(&Session {
                last_completed_turn: completed.map(str::to_owned),
                last_turn_outcome: None,
                terminal_activity: None,
                running_subagents: 0,
                running_subagent_models: Vec::new(),
                compact_plan: None,
                compact_hold: None,
                chat_id: chat_id.to_owned(),
                device_id: host,
                status,
                started_at: match status {
                    SessionStatus::Working => Some(now),
                    SessionStatus::AwaitingInput => started.or(Some(now)),
                    _ => None,
                },
                updated_at: now,
                held_by_subagents: false,
                compacting: false,
                background_tasks: Vec::new(),
                waiting: None,
                blocked_on_wait: false,
                goal: None,
            })
        });
        if let Some(core) = client.session_core(chat_id) {
            core.set_token_rate(
                matches!(status, SessionStatus::Working).then_some(DEMO_TOKEN_RATE),
            );
        }
    }

    fn cadence(&self, reasoning: bool) -> Duration {
        let ms = match self.options.stream_speed {
            StreamSpeed::Fast => 4,
            StreamSpeed::Realistic => lock(&self.rng).range(30, 140),
        };
        Duration::from_millis(if reasoning { ms / 3 + 1 } else { ms })
    }

    fn spawn_turn(
        self: &Arc<Self>,
        chat_id: String,
        user: Option<(String, String, String)>,
        steps: Vec<Step>,
        resume: Option<(usize, Vec<MessagePart>)>,
    ) {
        let root = self.cancel_token();
        if root.is_cancelled() {
            return;
        }
        if let (Some((_, prompt, _)), Ok(client)) = (&user, self.client()) {
            review::prompt_sent(&client, &chat_id, prompt);
        }
        let token = root.child_token();
        let turn_id = self.turn_seq.fetch_add(1, Ordering::Relaxed);
        if let Some((_, previous)) =
            lock(&self.turns).insert(chat_id.clone(), (turn_id, token.clone()))
        {
            previous.cancel();
        }
        let gate = lock(&self.turn_gates)
            .entry(chat_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let host = self.clone();
        crate::runtime::shared().spawn(async move {
            let _serial = gate.lock().await;
            if !token.is_cancelled() {
                host.run_turn(&chat_id, turn_id, user, steps, resume, token)
                    .await;
            }
            let idle = {
                let mut turns = lock(&host.turns);
                if turns.get(&chat_id).is_some_and(|(id, _)| *id == turn_id) {
                    turns.remove(&chat_id);
                }
                !turns.contains_key(&chat_id)
            };
            if idle && !root.is_cancelled() {
                host.drain_queue(&chat_id);
            }
        });
    }

    fn is_current_turn(&self, chat_id: &str, turn_id: u64) -> bool {
        lock(&self.turns)
            .get(chat_id)
            .is_none_or(|(id, _)| *id == turn_id)
    }

    async fn run_turn(
        self: &Arc<Self>,
        chat_id: &str,
        turn_id: u64,
        user: Option<(String, String, String)>,
        steps: Vec<Step>,
        resume: Option<(usize, Vec<MessagePart>)>,
        token: CancellationToken,
    ) {
        let Ok(client) = self.client() else { return };
        let Some(core) = client.session_core(chat_id) else {
            return;
        };
        let host = self.host_of(&client, chat_id);
        let now = now_ms();

        if let Some((message_id, prompt, author)) = &user {
            let adopted = core
                .snapshot()
                .entry(message_id)
                .is_some_and(|e| e.echo.is_none());
            if !adopted {
                let entry = transcripts::entry(
                    message_id,
                    MessageRole::User,
                    author,
                    now,
                    vec![transcripts::text("t0", prompt)],
                );
                let _ = core.write(|doc| doc.push_message(&entry));
            }
            let preview = crate::attachments::parse_user_message(prompt).text;
            let untitled = client
                .workspace
                .chat(chat_id)
                .is_some_and(|c| c.title.is_none());
            let _ = client.registry_write(|doc| {
                doc.set_chat_last_message(
                    chat_id,
                    &zeron_proto::view::single_line(&preview),
                    Utc::now(),
                    zeron_proto::SETTLE_AFTER_DAYS_DEFAULT,
                )?;
                if untitled {
                    let title: String = zeron_proto::view::single_line(&preview)
                        .chars()
                        .take(48)
                        .collect();
                    doc.rename_chat(chat_id, if title.is_empty() { "Image" } else { &title })?;
                }
                Ok(())
            });
        }
        self.set_status(&client, chat_id, SessionStatus::Working, None);

        let (entry_id, (mut index, mut written)) = match resume {
            Some(state) => {
                let snapshot = core.snapshot();
                let id = snapshot.entries[..snapshot.transcript_len]
                    .last()
                    .map(|e| e.id.clone())
                    .unwrap_or_default();
                (id, state)
            }
            None => {
                let entry_id = crate::new_id();
                match core.write(|doc| {
                    Ok(SegmentWriter::begin(doc, &entry_id, &host, now_ms())?.into_state())
                }) {
                    Ok(state) => (entry_id, state),
                    Err(_) => return,
                }
            }
        };
        let mut parts = written.clone();

        let sync = |parts: &[MessagePart], written: &mut Vec<MessagePart>, index: &mut usize| {
            let taken = std::mem::take(written);
            let at = *index;
            match core.write(|doc| {
                let mut writer = SegmentWriter::resume(doc, at, taken);
                writer.sync(parts)?;
                Ok(writer.into_state())
            }) {
                Ok((i, w)) => {
                    *index = i;
                    *written = w;
                }
                Err(err) => tracing::warn!(error = %err, "demo stream write failed"),
            }
        };

        let mut awaiting = false;
        let mut aborted = false;
        'steps: for step in steps {
            match step {
                Step::Reasoning(body) | Step::Text(body) if body.is_empty() => {}
                Step::Reasoning(body) => {
                    parts.push(MessagePart::Reasoning {
                        id: format!("r{}", parts.len()),
                        text: String::new(),
                    });
                    for word in words(&body) {
                        if token.is_cancelled() {
                            aborted = true;
                            break 'steps;
                        }
                        if let Some(MessagePart::Reasoning { text, .. }) = parts.last_mut() {
                            text.push_str(word);
                        }
                        sync(&parts, &mut written, &mut index);
                        tokio::time::sleep(self.cadence(true)).await;
                    }
                }
                Step::Text(body) => {
                    let continuing = matches!(parts.last(), Some(MessagePart::Text { .. }));
                    if !continuing {
                        parts.push(MessagePart::Text {
                            id: format!("t{}", parts.len()),
                            text: String::new(),
                        });
                    }
                    for word in words(&body) {
                        if token.is_cancelled() {
                            aborted = true;
                            break 'steps;
                        }
                        if let Some(MessagePart::Text { text, .. }) = parts.last_mut() {
                            text.push_str(word);
                        }
                        sync(&parts, &mut written, &mut index);
                        tokio::time::sleep(self.cadence(false)).await;
                    }
                }
                Step::Tool {
                    call,
                    output,
                    is_error,
                    run_ms,
                } => {
                    let mut part = transcripts::tool(
                        &format!("k{}", parts.len()),
                        call.clone(),
                        is_error,
                        output.as_deref(),
                    );
                    if let MessagePart::Tool { resolved, .. } = &mut part {
                        *resolved = false;
                    }
                    parts.push(part);
                    sync(&parts, &mut written, &mut index);
                    self.control_begins(&core, &call);
                    let wait = match self.options.stream_speed {
                        StreamSpeed::Fast => run_ms / 20,
                        StreamSpeed::Realistic => run_ms,
                    };
                    tokio::select! {
                        _ = token.cancelled() => { aborted = true; break 'steps; }
                        _ = tokio::time::sleep(Duration::from_millis(wait)) => {}
                    }
                    if let Some(MessagePart::Tool { resolved, .. }) = parts.last_mut() {
                        *resolved = true;
                    }
                    sync(&parts, &mut written, &mut index);
                    self.control_finishes(&core, &call);
                }
                Step::Part(part) => {
                    parts.push(part);
                    sync(&parts, &mut written, &mut index);
                }
                Step::Question(questions) => {
                    let request_id = crate::new_id();
                    self.control_asks(&core, &request_id);
                    parts.push(MessagePart::Input {
                        id: request_id.clone(),
                        request_id,
                        questions,
                        resolved: false,
                        answers: None,
                        asked_at_ms: None,
                        answered_at_ms: None,
                    });
                    sync(&parts, &mut written, &mut index);
                    awaiting = true;
                }
            }
        }

        if !awaiting {
            self.control_ends(&core, ControlState::Done);
        }
        let status = if aborted {
            MessageStatus::Aborted
        } else {
            MessageStatus::Complete
        };
        let final_parts = parts.clone();
        let _ = core
            .write(|doc| SegmentWriter::resume(doc, index, written).finish(&final_parts, status));
        let preview = parts
            .iter()
            .rev()
            .find_map(|p| match p {
                MessagePart::Text { text, .. } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
            .map(|t| {
                zeron_proto::view::single_line(
                    t.lines().find(|l| !l.trim().is_empty()).unwrap_or(""),
                )
            })
            .unwrap_or_default();
        let viewing = core.snapshot().revision > 0 && self.is_viewing(&core);
        let _ = client.registry_write(|doc| {
            if !preview.is_empty() {
                doc.set_chat_last_message(
                    chat_id,
                    &preview,
                    Utc::now(),
                    zeron_proto::SETTLE_AFTER_DAYS_DEFAULT,
                )?;
            }
            if viewing {
                doc.set_chat_seen(chat_id, Utc::now() + chrono::Duration::milliseconds(1))?;
            }
            Ok(())
        });
        if !self.is_current_turn(chat_id, turn_id) {
            return;
        }
        let status = if awaiting {
            SessionStatus::AwaitingInput
        } else {
            SessionStatus::Idle
        };
        self.set_status(
            &client,
            chat_id,
            status,
            (!aborted && !awaiting).then_some(entry_id.as_str()),
        );
    }

    fn revoke_computer(
        &self,
        client: &Arc<ClientInner>,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let chat_id = params["chatId"].as_str().unwrap_or_default();
        let revoked = chat_id == COMPUTER_CHAT && lock(&self.computer_stopped).insert(chat_id.to_owned());
        if revoked && let Some(core) = client.session_core(chat_id) {
            self.control_ends(&core, ControlState::Stopped);
            let now = now_ms();
            let host = client
                .workspace
                .chat(chat_id)
                .map(|chat| chat.device_id)
                .unwrap_or_default();
            let entry = transcripts::entry(
                &format!("revoked-{now}"),
                MessageRole::System,
                &host,
                now,
                vec![
                    transcripts::text("t0", COMPUTER_DESKTOP_REVOKED_NOTE),
                    transcripts::text("t1", RevokeSource::Stop.hint()),
                ],
            );
            core.write(|doc| doc.push_message(&entry))?;
        }
        Ok(serde_json::json!({ "revoked": revoked }))
    }

    fn fork_chat(
        &self,
        client: &Arc<ClientInner>,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let source_id = params["sourceChatId"].as_str().unwrap_or_default();
        let entry_id = params["entryId"].as_str().unwrap_or_default();
        let new_id = params["chatId"].as_str().unwrap_or_default().to_owned();
        let source = client
            .workspace
            .chat(source_id)
            .ok_or_else(|| ClientError::NotFound(source_id.to_owned()))?;
        let core = client
            .session_core(source_id)
            .ok_or_else(|| ClientError::NotFound(source_id.to_owned()))?;
        let entries = core.doc().read_entries().map_err(doc_err)?;
        let ix = entries
            .iter()
            .position(|e| e.id == entry_id && e.role == MessageRole::Assistant)
            .ok_or_else(|| ClientError::HostError("That reply is no longer in the chat.".into()))?;
        let end = entries[ix + 1..]
            .iter()
            .position(|e| e.role == MessageRole::User)
            .map_or(entries.len(), |n| ix + 1 + n);
        let seed = source.title.clone().unwrap_or_else(|| "chat".into());
        let chat = Chat {
            id: new_id.clone(),
            title: Some(format!("Fork: {seed}")),
            watching: Vec::new(),
            order: None,
            forked_from_chat_id: Some(source_id.to_owned()),
            created_at: Utc::now(),
            last_seen_at: None,
            ..source
        };
        lock(&self.reply_forks).insert(new_id, entries[..end].to_vec());
        client.registry_write(|doc| doc.upsert_chat(&chat))?;
        Ok(serde_json::to_value(&chat).unwrap_or_default())
    }

    fn is_viewing(&self, core: &SessionCore) -> bool {
        core.view_attached()
    }

    pub(crate) async fn host_rpc(
        self: &Arc<Self>,
        device_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        use zeron_rpc::methods as m;
        let client = self.client()?;
        if !client.network_online() || !self.host_online(&client, device_id) {
            return Err(ClientError::HostUnavailable(device_id.to_owned()));
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        match method {
            m::FORK_CHAT => return self.fork_chat(&client, &params),
            m::FETCH_TOOL_BLOB
                if !params["blobRef"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("--sub--") =>
            {
                return Ok(demo_blob(&params));
            }
            m::READ_TOOL_OUTPUT => return tools::output(device_id, &params),
            m::GET_SESSION_STATS => return Ok(tasks::session_stats(&params)),
            m::SEARCH_THREADS => return self.search_threads(&params),
            m::LIST_WORKSPACE_DIRECTORY => {
                return Ok(files::list(params["directory"].as_str().unwrap_or_default()));
            }
            m::READ_WORKSPACE_FILE => {
                if let Some(file) = files::read(params["path"].as_str().unwrap_or_default()) {
                    return Ok(file);
                }
            }
            m::COMPUTER_REVOKE_DESKTOP => return self.revoke_computer(&client, &params),
            m::STOP_CONTROL => {
                if let Some(core) = client.session_core(params["chatId"].as_str().unwrap_or_default()) {
                    self.control_ends(&core, ControlState::Stopped);
                }
                return Ok(serde_json::json!({}));
            }
            m::GET_CONTROL_SESSION => return Ok(self.control_session(&params)),
            m::GET_CONTROL_PICTURE => return Ok(self.control_picture(&params)),
            m::RESOLVE_LIMIT_OFFER | m::SET_LIMIT_RESUME => {
                return Ok(limit_rpc(&client, method == m::SET_LIMIT_RESUME, &params));
            }
            _ => {}
        }
        if let Some(reply) = plugins::answer(device_id, method, &params) {
            return reply;
        }
        if let Some(reply) = self.review_call(&client, device_id, method, &params) {
            return reply;
        }
        if let Some(reply) = lock(&self.git).handle(method, &params) {
            return reply;
        }
        if terminals::HostTerminals::handles(method) {
            return lock(&self.host_terminals).call(method, &params, now_ms());
        }
        if settings::HostSettings::handles(method) {
            return lock(&self.settings).call(device_id, method, &params);
        }
        if let Some(reply) = fixtures::today_reply(device_id, method, now_ms()) {
            return Ok(reply);
        }
        if let Some(catalog) = composer::invocation_catalog(method, &params) {
            return catalog;
        }
        if method == m::CONTINUE_IN_NEW_THREAD {
            return composer::continue_in_new_thread(&client, &params);
        }
        if let Some(reply) = composer::instance_models(method, &params) {
            return reply;
        }
        if let Some(reply) = tasks::host_call(&client, device_id, method, &params) {
            return reply;
        }
        if let Some(reply) = self.companion_rpc(&client, method, &params)? {
            return Ok(reply);
        }
        let chat_id = params["chatId"].as_str().unwrap_or_default().to_owned();
        let id = params["id"].as_str().unwrap_or_default().to_owned();
        let core = client
            .session_core(&chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.clone()))?;
        if method == m::STOP_BACKGROUND_TASK {
            return composer::stop_background_task(&core, &params);
        }
        let row = core
            .doc()
            .read_queue()
            .unwrap_or_default()
            .into_iter()
            .find(|q| q.id == id);
        let now = now_ms();
        let reply = match method {
            m::BEGIN_QUEUED_MESSAGE_EDIT => match row {
                None => serde_json::json!({ "outcome": "missing" }),
                Some(row) if row.delivery_gate.is_some() => {
                    serde_json::json!({ "outcome": "locked" })
                }
                Some(row) => {
                    let lease_id = crate::new_id();
                    let hash = text_hash(&row.text);
                    let gate = QueueDeliveryGate::Editing {
                        lease_id: lease_id.clone(),
                        owner_device_id: params["editorDeviceId"]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                        owner_instance_id: params["editorInstanceId"]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                        acquired_at_ms: now,
                        expires_at_ms: now + LEASE_MS,
                        base_text_hash: hash.clone(),
                    };
                    core.write(|doc| doc.set_queued_delivery_gate(&id, Some(&gate)))?;
                    lock(&self.leases).insert(
                        id.clone(),
                        Lease {
                            lease_id: lease_id.clone(),
                            expires_at_ms: now + LEASE_MS,
                        },
                    );
                    serde_json::json!({
                        "outcome": "acquired",
                        "leaseId": lease_id,
                        "text": row.text,
                        "baseTextHash": hash,
                        "expiresAtMs": now + LEASE_MS,
                    })
                }
            },
            m::RENEW_QUEUED_MESSAGE_EDIT => {
                let mut leases = lock(&self.leases);
                match leases.get_mut(&id) {
                    Some(lease) if Some(lease.lease_id.as_str()) == params["leaseId"].as_str() => {
                        lease.expires_at_ms = now + LEASE_MS;
                        serde_json::json!({ "outcome": "renewed" })
                    }
                    _ => serde_json::json!({ "outcome": "lost" }),
                }
            }
            m::FINISH_QUEUED_MESSAGE_EDIT => {
                let held = lock(&self.leases)
                    .get(&id)
                    .is_some_and(|l| Some(l.lease_id.as_str()) == params["leaseId"].as_str());
                match (row, held) {
                    (None, _) => serde_json::json!({ "outcome": "missing" }),
                    (Some(_), false) => serde_json::json!({ "outcome": "lost" }),
                    (Some(row), true)
                        if params["expectedTextHash"].as_str()
                            != Some(text_hash(&row.text).as_str()) =>
                    {
                        serde_json::json!({ "outcome": "conflict", "currentText": row.text })
                    }
                    (Some(_), true) => {
                        lock(&self.leases).remove(&id);
                        let outcome = match params["action"].as_str() {
                            Some("commit") => {
                                let text = params["text"].as_str().unwrap_or_default().to_owned();
                                core.write(|doc| doc.finish_queued_edit(&id, Some(&text), now))?;
                                "committed"
                            }
                            Some("discard") => {
                                core.write(|doc| doc.remove_queued(&id))?;
                                "discarded"
                            }
                            Some("cancel") => {
                                core.write(|doc| doc.finish_queued_edit(&id, None, now))?;
                                "cancelled"
                            }
                            _ => {
                                core.write(|doc| doc.finish_queued_edit(&id, None, now))?;
                                "released"
                            }
                        };
                        if !lock(&self.turns).contains_key(&chat_id) {
                            self.drain_queue(&chat_id);
                        }
                        serde_json::json!({ "outcome": outcome })
                    }
                }
            }
            m::SEND_QUEUED_MESSAGE_NOW | m::STEER_QUEUED_MESSAGE_NOW
                if row.as_ref().is_some_and(|row| row.awaiting_files) =>
            {
                core.write(|doc| {
                    doc.set_queued_send_now(&id, Some(zeron_doc::QueueSendNow::Interrupt))
                })?;
                serde_json::json!({ "sent": true, "waitsForFiles": true })
            }
            m::SEND_QUEUED_MESSAGE_NOW | m::STEER_QUEUED_MESSAGE_NOW => {
                let taken = core.write(|doc| doc.take_queued(&id))?;
                match taken {
                    Some(item) => {
                        let host = self.host_of(&client, &chat_id);
                        let text = if item.attachments.is_empty() {
                            item.text.clone()
                        } else {
                            crate::attachments::with_attachments(&item.text, &item.attachments)
                        };
                        let prompt = self.adopt_attachments(&client, &host, &text);
                        let steps = self.reply_for(&prompt);
                        self.spawn_turn(
                            chat_id.clone(),
                            Some((item.id, prompt, item.issued_by)),
                            steps,
                            None,
                        );
                        serde_json::json!({ "sent": true })
                    }
                    None => serde_json::json!({ "sent": false }),
                }
            }
            m::LIST_SKILLS => serde_json::json!([{
                "name": "review",
                "path": DEMO_SKILL_PATH,
                "description": "Review the current diff before it merges.",
                "enabled": true,
            }]),
            m::READ_WORKSPACE_FILE => {
                let path = params["path"].as_str().unwrap_or_default();
                let text = match path {
                    DEMO_SKILL_PATH => DEMO_SKILL_MD.to_owned(),
                    claude::SETTINGS_FILE => claude::settings_text(&lock(&self.claude_settings)),
                    _ => {
                        return Err(ClientError::HostError(format!(
                            "{path} is not on this host"
                        )));
                    }
                };
                serde_json::json!({
                    "checkoutId": "demo",
                    "path": path,
                    "size": text.len(),
                    "text": text,
                    "encoding": "utf8",
                    "readOnlyReason": "outsideWorkspace",
                    "truncated": false,
                })
            }
            m::REWIND_CHAT => {
                let entry_id = params["entryId"].as_str().unwrap_or_default();
                let prompt = core
                    .snapshot()
                    .entry(entry_id)
                    .map(|entry| {
                        entry
                            .message
                            .parts
                            .iter()
                            .filter_map(|part| match part {
                                MessagePart::Text { text, .. } => Some(text.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("\n\n")
                            .trim()
                            .to_owned()
                    })
                    .unwrap_or_default();
                let removed = core.write(|doc| doc.truncate_from(entry_id))?;
                serde_json::json!({ "prompt": prompt, "removed": removed })
            }
            m::CLOSE_PICK_PAGE => {
                let title = params["title"].as_str().unwrap_or_default().to_owned();
                let closed = core.write(|doc| doc.close_html_pages(std::slice::from_ref(&title)))?;
                serde_json::json!({ "closed": closed })
            }
            m::READ_CLAUDE_CONFIG => {
                serde_json::to_value(claude::snapshot(&lock(&self.claude_settings)))
                    .unwrap_or_default()
            }
            m::RUN_CLAUDE_LOCAL_COMMAND => {
                let command = params["command"].as_str().unwrap_or_default();
                if claude::side_command(command) {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    if chat_id == ERRORED_CHAT
                        && lock(&self.claude_failed).insert(command.to_owned())
                    {
                        return Err(ClientError::HostError(
                            "Claude Code exited before answering (status 1).".into(),
                        ));
                    }
                }
                serde_json::to_value(claude::run(&mut lock(&self.claude_settings), command))
                    .unwrap_or_default()
            }
            m::WRITE_CHAT_NOTE => {
                let message_id = params["messageId"].as_str().unwrap_or_default();
                let hint = params["hint"].as_str().map(|hint| transcripts::text(&crate::new_id(), hint));
                match params["text"].as_str() {
                    Some(text) => {
                        let mut parts = vec![transcripts::text("t0", text)];
                        parts.extend(hint);
                        let host = self.host_of(&client, &chat_id);
                        let entry = transcripts::entry(message_id, zeron_doc::MessageRole::System, &host, now, parts);
                        core.write(|doc| doc.push_message(&entry))?;
                    }
                    None => {
                        if let Some(part) = hint {
                            core.write(|doc| doc.append_part(message_id, &part))?;
                        }
                    }
                }
                serde_json::json!({ "ok": true })
            }
            m::MUTATE if params["op"] == "setChatConfig" => {
                let config: zeron_proto::ChatConfig =
                    serde_json::from_value(params["config"].clone())
                        .map_err(|err| ClientError::InvalidArgument(err.to_string()))?;
                client.registry_write(|doc| doc.set_chat_config(&chat_id, &config))?;
                if let Some(note) = params["note"]["text"].as_str() {
                    let mut parts = vec![transcripts::text("t0", note)];
                    parts.extend(
                        params["note"]["hint"]
                            .as_str()
                            .map(|hint| transcripts::text("t1", hint)),
                    );
                    let host = self.host_of(&client, &chat_id);
                    let entry = transcripts::entry(
                        &crate::new_id(),
                        zeron_doc::MessageRole::System,
                        &host,
                        now,
                        parts,
                    );
                    core.write(|doc| doc.push_message(&entry))?;
                }
                serde_json::json!({})
            }
            m::COMPACT_CHAT => {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let host = self.host_of(&client, &chat_id);
                let entry = transcripts::entry(
                    &crate::new_id(),
                    zeron_doc::MessageRole::System,
                    &host,
                    now,
                    vec![transcripts::text(
                        "t0",
                        "Context compacted · 184.3k → 21.0k tokens",
                    )],
                );
                core.write(|doc| {
                    doc.push_message(&entry)?;
                    doc.update_context_usage(Some(21_000), None)
                })?;
                serde_json::json!({ "compacted": true })
            }
            m::REMOVE_QUEUED_MESSAGE => {
                let removed = core.write(|doc| doc.remove_queued(&id))?;
                serde_json::json!({ "removed": removed })
            }
            other => return Err(ClientError::Unsupported(other.to_owned())),
        };
        Ok(reply)
    }

    fn companion_rpc(
        self: &Arc<Self>,
        client: &Arc<ClientInner>,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>> {
        use zeron_rpc::methods as m;
        let terminal = || params["terminalId"].as_str().unwrap_or_default().to_owned();
        let ok = serde_json::json!({ "ok": true });
        Ok(Some(match method {
            m::OPEN_TERMINAL => {
                let chat_id = params["chatId"].as_str().unwrap_or_default();
                let cwd = client
                    .workspace
                    .chat(chat_id)
                    .and_then(|c| c.cwd)
                    .unwrap_or_else(|| "/Users/dev".into());
                self.terminals.open(&cwd)
            }
            m::WRITE_TERMINAL => {
                let data = params["data"].as_str().unwrap_or_default();
                let bytes =
                    crate::live::b64::decode(data).unwrap_or_else(|| data.as_bytes().to_vec());
                self.terminals.write(&terminal(), &bytes)?;
                ok
            }
            m::RESIZE_TERMINAL => ok,
            m::CLOSE_TERMINAL => {
                self.terminals.close(&terminal());
                ok
            }
            m::FETCH_TOOL_BLOB => {
                let blob = params["blobRef"].as_str().unwrap_or_default();
                let doc_id = blob.split_once('/').map_or(blob, |(_, doc)| doc);
                let host = self.host_of(client, "chat-veil");
                let entries = transcripts::subagent_transcript(doc_id, &host, now_ms(), None)
                    .ok_or_else(|| ClientError::HostError("FetchToolBlob: no such blob".into()))?;
                serde_json::json!({ "text": serde_json::to_string(&entries).unwrap_or_default() })
            }
            m::FORK_SIDE_CHAT => {
                let source_id = params["sourceChatId"].as_str().unwrap_or_default();
                let chat_id = params["chatId"].as_str().unwrap_or_default().to_owned();
                let parent = params["parentChatId"]
                    .as_str()
                    .unwrap_or(source_id)
                    .to_owned();
                let mut chat = client
                    .workspace
                    .chat(source_id)
                    .ok_or_else(|| ClientError::HostError("Source chat no longer exists".into()))?;
                lock(&self.forks).insert(chat_id.clone(), source_id.to_owned());
                chat.title = chat.title.map(|t| format!("Fork of {t}"));
                chat.id = chat_id;
                chat.thread = None;
                chat.sidechat_source_chat_id = None;
                chat.child_kind = None;
                chat.delegation = None;
                chat.forked_from_chat_id = Some(source_id.to_owned());
                chat.created_by_chat_id = Some(parent);
                chat.created_at = Utc::now();
                chat.last_message_at = Some(Utc::now());
                chat.last_seen_at = Some(Utc::now());
                client
                    .registry_write(|doc| doc.upsert_chat(&chat))
                    .map_err(|e| ClientError::Internal(e.to_string()))?;
                serde_json::to_value(&chat).unwrap_or_default()
            }
            m::STOP_WAITING => {
                let chat_id = params["chatId"].as_str().unwrap_or_default();
                let session = client
                    .workspace
                    .state()
                    .0
                    .sessions
                    .iter()
                    .find(|s| s.chat_id == chat_id && s.waiting.is_some())
                    .cloned();
                let stopped = session.is_some();
                if let Some(mut session) = session {
                    session.waiting = None;
                    session.updated_at = Utc::now();
                    client
                        .registry_write(|doc| doc.upsert_session(&session))
                        .map_err(|e| ClientError::Internal(e.to_string()))?;
                }
                serde_json::json!({ "stopped": stopped })
            }
            _ => return Ok(None),
        }))
    }

    pub(crate) async fn host_subscribe(
        self: &Arc<Self>,
        device_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<crate::host_stream::HostStream> {
        use zeron_rpc::methods as m;
        let client = self.client()?;
        if !client.network_online() || !self.host_online(&client, device_id) {
            return Err(ClientError::HostUnavailable(device_id.to_owned()));
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        match method {
            m::SUBSCRIBE_TERMINAL => {
                let id = params["terminalId"].as_str().unwrap_or_default();
                let after = params["afterSeq"].as_u64().unwrap_or(0);
                Ok(crate::host_stream::HostStream::Local(
                    self.terminals.subscribe(id, after)?,
                ))
            }
            m::WATCH_DOC_MESSAGES => {
                let doc_id = params["chatId"].as_str().unwrap_or_default().to_owned();
                let host = self.host_of(&client, "chat-veil");
                let running = transcripts::VEIL_AGENTS
                    .iter()
                    .any(|(id, running)| *running && doc_id.ends_with(id));
                let steps = transcripts::subagent_steps(&doc_id);
                if steps == 0 {
                    return Err(ClientError::HostError(
                        "WatchDocMessages: no such doc".into(),
                    ));
                }
                let (tx, rx) = tokio::sync::mpsc::channel(16);
                let cancel = self.cancel_token();
                let started = now_ms();
                crate::runtime::shared().spawn(async move {
                    let mut step = if running {
                        steps.saturating_sub(2).max(1)
                    } else {
                        steps
                    };
                    loop {
                        let entries = transcripts::subagent_transcript(
                            &doc_id,
                            &host,
                            started,
                            running.then_some(step),
                        )
                        .unwrap_or_default();
                        let frame = serde_json::json!({ "reset": entries });
                        if tx.send(frame).await.is_err() || !running || step >= steps {
                            tokio::select! {
                                _ = cancel.cancelled() => return,
                                _ = tx.closed() => return,
                            }
                        }
                        tokio::select! {
                            _ = cancel.cancelled() => return,
                            _ = tokio::time::sleep(Duration::from_millis(2400)) => {}
                        }
                        step += 1;
                    }
                });
                Ok(crate::host_stream::HostStream::Local(rx))
            }
            other => Err(ClientError::Unsupported(other.to_owned())),
        }
    }

    pub(crate) async fn list_harnesses(&self, _device_id: &str) -> Vec<HarnessInfo> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut list = catalog::fallback_harnesses();
        for harness in &mut list {
            harness.supports_steering = Some(true);
            harness.steering_mode = Some("step-boundary".into());
            harness.enabled = Some(true);
            harness.supports_plan = true;
        }
        for (id, label) in [
            ("opencode", "OpenCode"),
            ("cursor", "Cursor"),
            ("devin", "Devin"),
            ("grok", "Grok"),
            ("hermes", "Hermes"),
            ("pi", "Pi"),
            ("antigravity", "Antigravity"),
            ("acp", "ACP agent"),
        ] {
            list.push(HarnessInfo {
                id: id.into(),
                label: label.into(),
                supports_steering: Some(false),
                steering_mode: Some("turn-boundary".into()),
                reasoning_levels: Vec::new(),
                installed: true,
                enabled: Some(true),
                access_modes: None,
                supports_plan: false,
            });
        }
        let disabled = lock(&self.settings).disabled_harnesses.clone();
        for harness in &mut list {
            if disabled.contains(&harness.id) {
                harness.enabled = Some(false);
            }
        }
        list
    }

    pub(crate) async fn list_models(&self, harness: &str) -> Vec<ModelInfo> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut models = match harness {
            "cursor" | "acp" => vec![ModelInfo {
                id: "default".into(),
                label: "Agent default".into(),
                description: None,
                reasoning_levels: Vec::new(),
                options: Vec::new(),
                is_new: false,
            }],
            _ => catalog::fallback_models(harness),
        };
        for model in &mut models {
            model.is_new = model.id == "claude-sonnet-5-5";
        }
        models
    }

    fn seeded_refs(path: &str) -> Vec<RepoRef> {
        let r = |name: &str, current: bool, worktree: Option<&str>| RepoRef {
            name: name.into(),
            current,
            worktree_path: worktree.map(str::to_owned),
            ..Default::default()
        };
        if path.contains("zeron") {
            vec![
                r("main", true, None),
                r(
                    "veil-fade",
                    false,
                    Some("/Users/dev/.zeron/worktrees/zeron-veil-fade"),
                ),
                r("feature/diff-pane", false, None),
                r("fix/tool-colors", false, None),
            ]
        } else {
            vec![r("main", true, None), r("staging", false, None)]
        }
    }

    pub(crate) async fn list_refs(&self, path: &str) -> Result<Vec<RepoRef>> {
        tokio::time::sleep(Duration::from_millis(120)).await;
        Ok(lock(&self.refs)
            .entry(path.to_owned())
            .or_insert_with(|| Self::seeded_refs(path))
            .clone())
    }

    pub(crate) async fn switch_ref(&self, path: &str, name: &str) -> Result<()> {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut refs = lock(&self.refs);
        let list = refs
            .entry(path.to_owned())
            .or_insert_with(|| Self::seeded_refs(path));
        if !list.iter().any(|r| r.name == name) {
            return Err(ClientError::NotFound(name.to_owned()));
        }
        for r in list.iter_mut() {
            r.current = r.name == name;
        }
        Ok(())
    }

    pub(crate) async fn create_worktree(&self, path: &str, base: &str) -> Result<String> {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let folder = path.rsplit('/').next().unwrap_or("repo");
        let worktree = format!(
            "/Users/dev/.zeron/worktrees/{folder}-{}",
            base.replace('/', "-")
        );
        let mut refs = lock(&self.refs);
        let list = refs
            .entry(path.to_owned())
            .or_insert_with(|| Self::seeded_refs(path));
        if let Some(r) = list
            .iter_mut()
            .find(|r| r.name == base && r.worktree_path.is_none())
        {
            r.worktree_path = Some(worktree.clone());
        }
        Ok(worktree)
    }

    pub(crate) async fn list_folders(
        &self,
        device_id: &str,
        path: Option<String>,
    ) -> Result<FolderListing> {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let home = if device_id == fixtures::VPS {
            "/srv"
        } else {
            "/Users/dev"
        };
        let path = path.unwrap_or_else(|| home.to_owned());
        let names: &[&str] = match path.as_str() {
            "/Users/dev" => &[
                "Documents",
                "Downloads",
                "Projects",
                "scratch",
                "zeron",
                "zeron-ios",
            ],
            "/Users/dev/Documents" => &["notes", "specs"],
            "/Users/dev/Projects" => &["blog", "dotfiles", "playground", "zeron"],
            "/Users/dev/Projects/zeron" => &["apps", "crates", "docs", "edge"],
            "/Users/dev/Projects/blog" => &["content", "public"],
            "/srv" => &["backups", "deploys"],
            "/srv/deploys" => &["edge", "landing"],
            _ => &[],
        };
        const REPOS: &[&str] = &[
            "zeron",
            "zeron-ios",
            "dotfiles",
            "blog",
            "playground",
            "edge",
            "landing",
        ];
        Ok(FolderListing {
            path,
            entries: names
                .iter()
                .map(|name| FolderEntry {
                    name: (*name).into(),
                    is_dir: true,
                    is_repo: REPOS.contains(name),
                })
                .collect(),
            truncated: false,
        })
    }

    pub(crate) async fn upload(
        &self,
        client: &Arc<ClientInner>,
        device_id: &str,
        name: &str,
        data: Vec<u8>,
        progress: Option<ProgressFn>,
    ) -> Result<String> {
        for step in 1..=4 {
            tokio::time::sleep(Duration::from_millis(60)).await;
            if let Some(progress) = &progress {
                progress(step as f64 / 4.0);
            }
        }
        let path = format!("/Users/dev/.zeron/uploads/{}-{name}", &crate::new_id()[..8]);
        let bytes = Arc::new(data);
        lock(&self.uploads).insert(path.clone(), bytes.clone());
        client.attachment_cache.put(device_id, &path, bytes);
        Ok(path)
    }

    pub(crate) async fn read_attachment(&self, path: &str) -> Result<Arc<Vec<u8>>> {
        if self.options.flaky_pages
            && let Some(page) = pages::read(path, true)
        {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let mut reads = lock(&self.page_reads);
            let read = reads.entry(path.to_owned()).or_default();
            *read += 1;
            if *read <= 3 {
                return Err(ClientError::HostError("The host did not answer.".into()));
            }
            return Ok(Arc::new(page));
        }
        if let Some(bytes) = lock(&self.uploads).get(path) {
            return Ok(bytes.clone());
        }
        if let Some(bytes) = visuals::read(path).or_else(|| files::chart(path)) {
            return Ok(Arc::new(bytes));
        }
        if let Some(bytes) = pages::read(path, false).or_else(|| composer::icon(path)) {
            return Ok(Arc::new(bytes));
        }
        transcripts::DEMO_IMAGES
            .iter()
            .find(|(p, ..)| *p == path)
            .map(|(_, w, h, seed)| Arc::new(png::gradient(*w, *h, *seed)))
            .ok_or_else(|| ClientError::NotFound(path.to_owned()))
    }
}

fn asks_again(core: &SessionCore) -> bool {
    let snapshot = core.snapshot();
    let turn: Vec<_> = snapshot
        .transcript()
        .iter()
        .rev()
        .map(|entry| &entry.message)
        .take_while(|message| message.role != MessageRole::User)
        .collect();
    let asked = turn
        .iter()
        .flat_map(|message| &message.parts)
        .filter(|part| matches!(part, MessagePart::Input { .. }))
        .count();
    asked == 1
        && snapshot
            .transcript()
            .iter()
            .rev()
            .find(|entry| entry.message.role == MessageRole::User)
            .is_some_and(|entry| {
                entry.message.parts.iter().any(
                    |part| matches!(part, MessagePart::Text { text, .. } if text.contains("?ask-twice")),
                )
            })
}

fn words(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b' ' || bytes[i] == b'\n' {
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\n') {
                i += 1;
            }
            out.push(&body[start..i]);
            start = i;
        } else {
            i += 1;
        }
    }
    if start < body.len() {
        out.push(&body[start..]);
    }
    out
}

fn text_hash(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn limit_rpc(
    client: &Arc<ClientInner>,
    toggle: bool,
    params: &serde_json::Value,
) -> serde_json::Value {
    let chat_id = params["chatId"].as_str().unwrap_or_default();
    let mut changed = false;
    for (device, mut limits) in client.workspace.limits() {
        let Some(i) = limits.chats.iter().position(|c| c.chat_id == chat_id) else {
            continue;
        };
        match (toggle, params["choice"].as_str()) {
            (true, _) => limits.chats[i].auto = params["auto"].as_bool().unwrap_or(true),
            (false, Some("hold")) => {
                if let Some(offer) = &mut limits.chats[i].offer {
                    offer.act_at = None;
                }
            }
            (false, Some("switch")) => {
                limits.chats.remove(i);
            }
            (false, _) => limits.chats[i].offer = None,
        }
        changed = true;
        client.limits_changed(&device, limits);
    }
    serde_json::json!({ "changed": changed })
}

fn demo_blob(params: &serde_json::Value) -> serde_json::Value {
    let blob_ref = params["blobRef"].as_str().unwrap_or_default();
    let text = match blob_ref.strip_suffix(".diff") {
        Some(_) => serde_json::to_string(&zeron_proto::ToolDiff {
            path: "crates/ui/src/markdown/veil.rs".into(),
            old_text: Some("fn veil(alpha: f32) -> f32 {\n    alpha\n}\n".into()),
            new_text: "fn veil(alpha: f32) -> f32 {\n    alpha.clamp(0.0, 1.0) * VEIL_DIM\n}\n\nconst VEIL_DIM: f32 = 0.6;\n".into(),
            start_line: Some(41),
            truncated: false,
            total_additions: None,
            total_deletions: None,
        })
        .unwrap_or_default(),
        None => (1..=60).map(|i| format!("line {i} of the full output\n")).collect(),
    };
    serde_json::json!({ "text": text })
}

