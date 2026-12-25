//! Sessions: one chat's doc mirror, its incrementally maintained transcript,
//! the composer state, and every command a viewer can issue.
//!
//! Writer discipline (what a viewer writes into the session doc):
//! - `commands`: append-only own entries (run / steer / interrupt /
//!   respondInput) with client-minted message ids for optimistic echo;
//! - `queue`: enqueue + reorder. Edits and removals go through the host
//!   (lease / acknowledgement RPCs) because it serializes them with delivery.
//!
//! The host writes all transcript entries and command outcomes.

mod background;
mod compaction;
mod control;
mod freshness;
mod memo;
mod prediction;
mod review;
mod snapshot;
#[cfg(test)]
mod tests;
pub(crate) mod transcript;
mod host_watch;

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use tokio::sync::watch;
use zeron_doc::{
    CommandBasedOn, MessagePart, MessageRole, MessageStatus, QueueDeliveryGate, QueueSendNow, QueuedMessage,
    SessionCommandEntry, SessionCommandPayload, SessionCommandStatus, SessionDoc,
    SessionMessageEntry,
};
use zeron_sync::attachment_store::{HeldBody, HeldPayload, HeldSend, HeldUpload};
use zeron_proto::{
    ChatIndicator, ContextUsage, RunRequest, SandboxLevel, UserInputAnswer, UserInputQuestion,
    WorktreeSpec, transcript::CompactionWait,
};

pub use background::BackgroundRoster;
pub use control::ControlSessions;
pub use memo::Memo;
pub use review::{NextReviewer, ReviewChip, ReviewSnapshot, model_levels};
pub use snapshot::{
    AppendHint, ComposerState, Entry, HostCapabilities, HostInfo, InputRequest, LiveStatus,
    LocalEcho, PendingKind, PendingSend, QueueGate, QueueItem, QueuePrimaryAction, RoomState,
    SessionSnapshot, SnapshotDelta, TranscriptLoad,
};
use transcript::{Dirty, Tracker};

use crate::attachments;
use crate::client::ClientInner;
use crate::connectivity::{ConnectivityState, SendState, send_state};
use crate::error::{ClientError, Result};
use crate::{lock, now_ms, read, write};

const REFRESH_FRAME: std::time::Duration = std::time::Duration::from_millis(16);
const LOAD_PATIENCE_MS: i64 = 20_000;
/// Longer than a slice takes on a slow signal, and shorter than anyone watches a number stand still.
const TRANSFER_STALLED_MS: i64 = 12_000;

impl Drop for SessionCore {
    fn drop(&mut self) {
        self.tasks.cancel();
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BusyPolicy {
    #[default]
    Queue,
    Steer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueAction {
    SendNow,
    Steer,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingAttachment {
    pub name: String,
    pub mime_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendRequest {
    pub text: String,
    pub attachments: Vec<OutgoingAttachment>,
    pub worktree: Option<WorktreeSpec>,
    pub busy: BusyPolicy,
}

impl SendRequest {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    Started { message_id: String },
    Steered { message_id: String },
    Queued { queue_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub path: String,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEditLease {
    pub row_id: String,
    pub lease_id: String,
    pub text: String,
    pub base_text_hash: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueEditStart {
    Acquired(QueueEditLease),
    Locked,
    Missing,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEditAction {
    Commit,
    Cancel,
    Discard,
    Release,
}

impl QueueEditAction {
    fn wire(self) -> &'static str {
        match self {
            QueueEditAction::Commit => "commit",
            QueueEditAction::Cancel => "cancel",
            QueueEditAction::Discard => "discard",
            QueueEditAction::Release => "releaseUnchanged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEditFinish {
    Finished,
    Conflict,
    Missing,
    Lost,
    Unavailable,
}

struct CoreState {
    tracker: Tracker,
    queue: Vec<QueuedMessage>,
    commands: Vec<SessionCommandEntry>,
    held: Vec<HeldSend>,
    kept: HashMap<String, Vec<String>>,
    context_usage: Option<ContextUsage>,
    echoes: HashMap<String, Arc<Entry>>,
    setup_placeholder: Option<Arc<Entry>>,
    pending: Vec<PendingSend>,
    grace_started: HashMap<String, i64>,
    upload_beat: i64,
    /// When the share of the files that has landed last changed.
    upload_moved: i64,
    /// Rows this phone asked to go now, with their last edit then, and the ones the host left for the turn's end.
    wished: HashMap<String, Option<i64>>,
    left_for_later: HashSet<String>,
    queue_actions_pending: HashSet<String>,
    queue_error: Option<String>,
    last_submitted: Option<String>,
    transfer_progress: Option<f64>,
    hydrated: bool,
    transcript_revision: u64,
    composer_revision: u64,
    token_rate: Option<u32>,
    control: control::ControlLog,
    compaction: Option<(CompactionWait, i64)>,
    /// This device's own `CompactChat` is in flight.
    compacting: bool,
    kept_full_history: Option<i64>,
    prediction: Option<zeron_proto::prediction::ComposerPrediction>,
    session: Option<zeron_proto::Session>,
    shell_output: Option<(String, Vec<String>)>,
    review: review::ReviewState,
    walks: HashMap<String, background::AgentWalk>,
    widen: Option<bool>,
    doubt: Option<freshness::Doubt>,
    heard_ms: i64,
}

pub(crate) struct SessionCore {
    pub(crate) chat_id: String,
    client: Weak<ClientInner>,
    room: Mutex<Option<Arc<crate::live::room::Room>>>,
    initial_cursor: u64,
    journaled: std::sync::atomic::AtomicI64,
    attached_at_ms: std::sync::atomic::AtomicI64,
    refresh_wake: Arc<tokio::sync::Notify>,
    tasks: tokio_util::sync::CancellationToken,
    doc: Arc<SessionDoc>,
    write_gate: Mutex<()>,
    dirty: Arc<Mutex<Dirty>>,
    _subscription: loro::Subscription,
    state: Mutex<CoreState>,
    transcript_tx: watch::Sender<Arc<SessionSnapshot>>,
    composer: RwLock<Arc<ComposerState>>,
    recompute_gate: Mutex<()>,
    view_attached: AtomicBool,
    rate_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    control_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    prediction_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    output_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    freshness_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    pages_watch: Mutex<Option<tokio_util::sync::CancellationToken>>,
    /// Last open/attach/detach (warm-set eviction order).
    touched_ms: std::sync::atomic::AtomicI64,
    /// What the last view of this chat laid out, for the next one. The type is the view's own.
    layout: Mutex<Option<Box<dyn Any + Send>>>,
}

impl SessionCore {
    pub(crate) fn new(
        chat_id: &str,
        client: &Arc<ClientInner>,
        doc: SessionDoc,
        cursor: u64,
    ) -> Arc<Self> {
        let doc = Arc::new(doc);
        let dirty = Arc::new(Mutex::new(Dirty::all()));
        let sink = dirty.clone();
        let subscription = doc.doc().subscribe_root(Arc::new(move |event| {
            lock(&sink).observe(&event);
        }));
        let (transcript_tx, _) = watch::channel(Arc::new(SessionSnapshot {
            chat_id: chat_id.to_owned(),
            ..Default::default()
        }));
        let composer = Arc::new(empty_composer(chat_id));
        let refresh_wake = Arc::new(tokio::sync::Notify::new());
        let tasks = client.cancel.child_token();
        let core = Arc::new(Self {
            chat_id: chat_id.to_owned(),
            client: Arc::downgrade(client),
            room: Mutex::new(None),
            initial_cursor: cursor,
            journaled: std::sync::atomic::AtomicI64::new(0),
            attached_at_ms: std::sync::atomic::AtomicI64::new(0),
            refresh_wake: refresh_wake.clone(),
            tasks: tasks.clone(),
            doc,
            write_gate: Mutex::new(()),
            dirty,
            _subscription: subscription,
            state: Mutex::new(CoreState {
                tracker: Tracker::new(),
                queue: Vec::new(),
                commands: Vec::new(),
                held: client
                    .live()
                    .and_then(|live| live.store.held_sends_for(chat_id).ok())
                    .unwrap_or_default(),
                kept: client
                    .live()
                    .map(|live| live.escorts.kept_for_chat(chat_id))
                    .unwrap_or_default()
                    .into_iter()
                    .fold(HashMap::new(), |mut kept, (message, upload)| {
                        kept.entry(message).or_insert_with(Vec::new).push(upload);
                        kept
                    }),
                context_usage: None,
                echoes: HashMap::new(),
                setup_placeholder: None,
                pending: Vec::new(),
                grace_started: HashMap::new(),
                upload_beat: 0,
                upload_moved: 0,
                wished: HashMap::new(),
                left_for_later: HashSet::new(),
                queue_actions_pending: HashSet::new(),
                queue_error: None,
                last_submitted: None,
                transfer_progress: None,
                hydrated: false,
                transcript_revision: 0,
                composer_revision: 0,
                token_rate: None,
                control: Default::default(),
                compaction: None,
                compacting: false,
                kept_full_history: None,
                prediction: None,
                session: None,
                shell_output: None,
                review: review::ReviewState::default(),
                walks: HashMap::new(),
                widen: None,
                doubt: None,
                heard_ms: 0,
            }),
            transcript_tx,
            composer: RwLock::new(composer),
            recompute_gate: Mutex::new(()),
            view_attached: AtomicBool::new(false),
            rate_watch: Mutex::new(None),
            control_watch: Mutex::new(None),
            prediction_watch: Mutex::new(None),
            output_watch: Mutex::new(None),
            freshness_watch: Mutex::new(None),
            pages_watch: Mutex::new(None),
            touched_ms: std::sync::atomic::AtomicI64::new(now_ms()),
            layout: Mutex::new(None),
        });
        let weak = Arc::downgrade(&core);
        crate::runtime::shared().spawn(async move {
            loop {
                tokio::select! {
                    _ = tasks.cancelled() => return,
                    _ = refresh_wake.notified() => {}
                }
                let Some(core) = weak.upgrade() else { return };
                core.refresh();
                drop(core);
                tokio::time::sleep(REFRESH_FRAME).await;
            }
        });
        core
    }

    pub(crate) fn schedule_refresh(&self) {
        self.refresh_wake.notify_one();
    }

    pub(crate) fn room(&self) -> Option<Arc<crate::live::room::Room>> {
        lock(&self.room).clone()
    }

    pub(crate) fn close_room(&self) {
        let room = lock(&self.room).take();
        drop(room);
    }

    pub(crate) fn ensure_room(self: &Arc<Self>, client: &Arc<ClientInner>) {
        let Some(live) = client.live() else { return };
        let mut slot = lock(&self.room);
        if slot.is_some() {
            return;
        }
        let Some(chat) = client.workspace.chat(&self.chat_id) else {
            return;
        };
        if chat.room_gen.unwrap_or(1) < 2 {
            drop(slot);
            let newly = !std::mem::replace(&mut lock(&self.state).hydrated, true);
            if newly {
                self.schedule_refresh();
            }
            return;
        }
        let core = Arc::downgrade(self);
        let on_applied: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Some(core) = core.upgrade() {
                if core
                    .room()
                    .is_some_and(|r| r.status.caught_up.load(Ordering::Acquire))
                {
                    let newly = {
                        let mut st = lock(&core.state);
                        !std::mem::replace(&mut st.hydrated, true)
                    };
                    if newly {
                        tracing::debug!(chat = %core.chat_id, "session hydrated from the room");
                    }
                }
                core.schedule_refresh();
            }
        });
        let weak_client = Arc::downgrade(client);
        let status_core = Arc::downgrade(self);
        let on_status: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if let Some(client) = weak_client.upgrade() {
                client.recompute_connectivity();
                if let Some(core) = status_core.upgrade() {
                    core.recompute_composer(&client);
                }
            }
        });
        *slot = Some(crate::live::room::Room::start(
            &self.doc,
            &self.chat_id,
            self.initial_cursor,
            crate::live::room::RoomDeps {
                bearer: crate::live::LiveBackend::bearer(client),
                edge: live.edge.clone(),
                device_id: client.config.device_id.clone(),
                store: live.store.clone(),
                on_applied,
                on_status,
                cancel: client.cancel.clone(),
                relay_layer: client.config.relay_layer,
                route: self.relay_route(client, &chat),
                journaled: self.journaled.load(Ordering::Acquire),
                path: client.path_gate(),
            },
        ));
    }

    pub(crate) fn set_journaled(&self, ordinal: i64) {
        self.journaled.store(ordinal, Ordering::Release);
    }

    fn relay_route(
        &self,
        client: &Arc<ClientInner>,
        chat: &zeron_proto::Chat,
    ) -> crate::live::room::RelayRoute {
        use zeron_proto::relay_gen::CHAT_RELAY_CAPABILITY;
        let workspace = client.workspace.snapshot();
        let device = workspace.device(&chat.device_id);
        let host_online = device.is_some_and(|d| d.online);
        let on_screen = self.view_attached();
        let generation = chat.room_gen.unwrap_or(1);
        crate::live::room::RelayRoute {
            generation,
            host: chat.device_id.clone(),
            host_reads_queue: device
                .is_some_and(|d| d.capabilities.iter().any(|c| c == CHAT_RELAY_CAPABILITY)),
            on_screen,
            host_online,
        }
    }

    pub(crate) fn refresh_relay(&self, client: &Arc<ClientInner>) {
        let Some(room) = self.room() else { return };
        let Some(chat) = client.workspace.chat(&self.chat_id) else {
            return;
        };
        room.set_route(&self.relay_route(client, &chat));
    }

    pub(crate) fn flush(&self) {
        if let Some(room) = self.room() {
            room.flush();
        }
    }

    pub(crate) fn doc(&self) -> &Arc<SessionDoc> {
        &self.doc
    }

    fn client(&self) -> Result<Arc<ClientInner>> {
        self.client.upgrade().ok_or(ClientError::Closed)
    }

    pub(crate) fn set_hydrated(&self) {
        lock(&self.state).hydrated = true;
    }

    pub(crate) fn write<R>(
        &self,
        f: impl FnOnce(&SessionDoc) -> std::result::Result<R, zeron_doc::DocError>,
    ) -> Result<R> {
        let result = {
            let _gate = lock(&self.write_gate);
            let client = self.client()?;
            if let Some(live) = client.live() {
                live.persist_registry(&client)?;
            }
            let result = f(&self.doc)?;
            if let Some(live) = client.live() {
                live.store
                    .schedule_sync_job(&self.chat_id, crate::live::delivery::JOB)
                    .map_err(|err| ClientError::Storage(err.to_string()))?;
                live.delivery_wake.notify_one();
            }
            result
        };
        self.refresh();
        Ok(result)
    }

    pub(crate) fn snapshot(&self) -> Arc<SessionSnapshot> {
        self.transcript_tx.borrow().clone()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Arc<SessionSnapshot>> {
        self.transcript_tx.subscribe()
    }

    pub(crate) fn composer(&self) -> Arc<ComposerState> {
        read(&self.composer).clone()
    }

    pub(crate) fn send_state(&self) -> Option<SendState> {
        oldest_state(&lock(&self.state).pending)
    }

    pub(crate) fn ask(&self) -> Option<crate::workspace::Ask> {
        let request = self.composer().open_input.clone()?;
        Some(
            if self.snapshot().input_answers.contains_key(&request.request_id) {
                crate::workspace::Ask::Answered(request.request_id)
            } else {
                crate::workspace::Ask::Open(request)
            },
        )
    }

    /// When this device's oldest unadopted send was made, if one waits.
    pub(crate) fn oldest_pending_send_ms(&self) -> Option<i64> {
        lock(&self.state).pending.iter().map(|p| p.sent_at_ms).min()
    }

    pub(crate) fn has_pending_sends(&self) -> bool {
        !lock(&self.state).pending.is_empty()
            || self.room().is_some_and(|room| room.has_pending_pushes())
    }

    pub(crate) fn refresh(&self) {
        let Ok(client) = self.client() else { return };
        let dirty = std::mem::take(&mut *lock(&self.dirty));
        let now = now_ms();
        let degraded = client.chat_delivery_degraded(&self.chat_id);
        let workspace = client.workspace.snapshot();
        let (indicator_working, working_since_ms, compacting) = workspace
            .session(&self.chat_id)
            .map_or((false, None, false), |row| {
                (
                    row.host_indicator == ChatIndicator::Working && !row.held_by_subagents,
                    row.working_since_ms,
                    row.compacting,
                )
            });
        let machine = workspace
            .session(&self.chat_id)
            .filter(|row| zeron_proto::is_cloud_device(&row.device_id, ""))
            .map_or(MachineWait::Up, |row| {
                if client.cloud_machine_updating(&row.device_id) {
                    MachineWait::Updating
                } else if client.cloud_machine_slow(&row.device_id) {
                    MachineWait::Slow
                } else if !workspace.device(&row.device_id).is_some_and(|d| d.online) {
                    MachineWait::Booting
                } else {
                    MachineWait::Up
                }
            });
        let cloud_booting = machine == MachineWait::Booting;
        let restored_at_ms = workspace
            .session(&self.chat_id)
            .filter(|row| zeron_proto::is_cloud_device(&row.device_id, ""))
            .and_then(|row| client.cloud_store_restored(&row.device_id, now));
        drop(workspace);
        let room = self.room();
        let mut transcript_event = None;
        let ask_before = self.ask();
        let send_before;
        let send_after;
        let mut ran_uploads: Vec<String> = Vec::new();
        {
            let mut st = lock(&self.state);
            send_before = oldest_state(&st.pending);
            let change = st.tracker.refresh(self.doc.doc(), &dirty);
            if change.is_some() {
                st.heard_ms = now;
            }
            if dirty.queue {
                st.queue = self.doc.read_queue().unwrap_or_default();
                follow_wishes(&mut st);
            }
            if dirty.commands {
                st.commands = self.doc.read_commands().unwrap_or_default();
            }
            if dirty.meta {
                st.context_usage = self.doc.context_usage();
            }
            let held = matches!(machine, MachineWait::Updating | MachineWait::Slow);
            let echoes_changed =
                derive_pending(&mut st, &client.config.device_id, degraded, held, now);
            if !st.kept.is_empty() {
                let ran: Vec<String> = st
                    .kept
                    .keys()
                    .filter(|message| st.tracker.contains_id(message))
                    .cloned()
                    .collect();
                for message in ran {
                    ran_uploads.extend(st.kept.remove(&message).unwrap_or_default());
                }
            }
            send_after = oldest_state(&st.pending);
            let previous = self.snapshot();
            let streaming = st
                .tracker
                .entries()
                .last()
                .is_some_and(|e| e.is_streaming());
            // Saved mid-turn and with no way to hear the rest, a streaming tail
            // is only a copy of what was. "Writing…" with a clock running would
            // read as stuck, for as long as the host stays away.
            let working = (indicator_working || streaming) && !degraded;
            let wait = CompactionWait::of(
                compacting,
                st.session.as_ref().and_then(|session| session.compact_plan),
                !working,
            );
            st.compaction = match (wait, st.compaction.take()) {
                (Some(wait), Some((last, since))) if wait == last => Some((wait, since)),
                (wait, _) => wait.map(|wait| (wait, now)),
            };
            let live = LiveFlags {
                working,
                behind: working && st.doubt.as_ref().is_some_and(|doubt| doubt.shows(room.as_deref(), now)),
                catching_up: st.doubt.as_ref().is_some_and(|doubt| doubt.catches_up(room.as_deref(), now)),
                working_since_ms,
                cloud_booting,
                token_rate: st.token_rate.filter(|_| working),
                controls: st.control.sessions(),
                limits_rev: client.workspace.limits_rev(),
                compaction: st.compaction.clone(),
                restored_at_ms,
            };
            let placeholder_changed = refresh_setup_placeholder(&mut st, machine);
            let live_changed = previous.working != live.working
                || previous.behind != live.behind
                || previous.catching_up != live.catching_up
                || previous.compaction != live.compaction
                || previous.working_since_ms != live.working_since_ms
                || previous.token_rate != live.token_rate
                || !Arc::ptr_eq(&previous.controls, &live.controls)
                || previous.limits_rev != live.limits_rev
                || previous.hydrated != st.hydrated
                || previous.restored_at_ms != live.restored_at_ms
                || placeholder_changed;
            let answers = sent_answers(&st.commands, now);
            let answers_changed = *previous.input_answers != answers;
            if change.is_some()
                || echoes_changed
                || dirty.meta
                || live_changed
                || answers_changed
                || st.transcript_revision == 0
            {
                st.transcript_revision += 1;
                let answers = if answers_changed {
                    Arc::new(answers)
                } else {
                    previous.input_answers.clone()
                };
                let snapshot = build_snapshot(&self.chat_id, &st, change, live, answers, &previous);
                transcript_event = Some(snapshot.revision);
                self.transcript_tx.send_replace(Arc::new(snapshot));
            }
        }
        if let Some(revision) = transcript_event {
            client.events.session(&self.chat_id, revision);
        }
        if let Some(live) = client.live() {
            for upload_id in ran_uploads {
                live.escorts.remove_stored(&upload_id);
            }
        }
        self.recompute_composer(&client);
        if send_before != send_after || ask_before != self.ask() {
            client.recompute_workspace();
        }
        if self.view_attached() {
            self.sync_review(&client);
        }
    }

    pub(crate) fn recompute_composer(&self, client: &Arc<ClientInner>) {
        let _gate = lock(&self.recompute_gate);
        let workspace = client.workspace.snapshot();
        let row = workspace.session(&self.chat_id).cloned();
        let snapshot = self.snapshot();
        let degraded = client.chat_delivery_degraded(&self.chat_id);
        let room = client.room_state(&self.chat_id);
        let mut st = lock(&self.state);
        let asking: Vec<Arc<Entry>> =
            st.tracker.briefs().iter().filter(|(_, brief)| brief.asks).map(|(entry, _)| entry.clone()).collect();
        let host_id = row
            .as_ref()
            .map(|r| r.device_id.clone())
            .unwrap_or_default();
        let device = workspace.device(&host_id);
        let capabilities =
            client.host_capabilities(&host_id, row.as_ref().and_then(|r| r.harness.as_deref()));
        let indicator = row.as_ref().map_or(ChatIndicator::Idle, |r| r.indicator);
        let host_indicator = row
            .as_ref()
            .map_or(ChatIndicator::Idle, |r| r.host_indicator);
        let parked = row.as_ref().is_some_and(|r| r.held_by_subagents);
        let busy = matches!(
            host_indicator,
            ChatIndicator::Working | ChatIndicator::AwaitingInput
        ) && !parked;
        let turn_running =
            (host_indicator == ChatIndicator::Working && !parked) || snapshot.streaming;
        let mut held = held_reasons(&st.commands);
        if turn_running {
            held.extend(st.left_for_later.iter().map(|id| (id.as_str(), "waits for the turn to end")));
        }
        let queue = st
            .queue
            .iter()
            .map(|item| {
                let mut queued = queue_item(
                    item,
                    &client.config.device_id,
                    &st.queue_actions_pending,
                    &capabilities,
                    held.get(item.id.as_str()).copied(),
                );
                queued.from_label = zeron_proto::transcript::queue_from_label(
                    &self.chat_id,
                    item.from_chat_id.as_deref(),
                    &item.text,
                    |id| client.workspace.chat(id).and_then(|chat| chat.title),
                );
                queued
            })
            .collect();
        let compacting = st.compacting || row.as_ref().is_some_and(|r| r.compacting);
        let compact_blocked = compaction::compact_blocked(compacting, busy || snapshot.streaming);
        let resume_compaction = compact_blocked
            .is_none()
            .then(|| {
                compaction::resume_offer(
                    row.as_deref(),
                    st.context_usage.and_then(|u| u.tokens),
                    st.kept_full_history,
                )
            })
            .flatten();
        let transcript_load = self.transcript_load(client, &snapshot, row.as_deref(), device);
        let mut next = ComposerState {
            chat_id: self.chat_id.clone(),
            revision: 0,
            title: row
                .as_ref()
                .map_or_else(|| "New session".into(), |r| r.title.clone()),
            host: HostInfo {
                device_id: host_id.clone(),
                name: device.map(|d| d.name.clone()),
                online: device.is_some_and(|d| d.online),
                capabilities,
            },
            live: LiveStatus {
                indicator,
                turn_running,
                working_since_ms: row.as_ref().and_then(|r| r.working_since_ms),
                streaming: snapshot.streaming,
                can_interrupt: (busy || host_indicator == ChatIndicator::Waiting || snapshot.streaming) && !degraded,
                resumable: !busy
                    && st.pending.is_empty()
                    && (parked
                        || !matches!(
                            indicator,
                            ChatIndicator::Working | ChatIndicator::AwaitingInput
                        ))
                    && snapshot.transcript().last().is_some_and(|entry| {
                        zeron_doc::schema::turn_stopped(&entry.message)
                            && !just_sent(&entry.message, crate::now_ms())
                    }),
            },
            queue,
            pending_sends: st.pending.clone(),
            send_state: oldest_state(&st.pending),
            delivery_degraded: degraded,
            room,
            transfer_progress: st.transfer_progress,
            open_input: open_input(&asking, &st.commands, now_ms()),
            transfer_stalled: st.transfer_progress.is_some()
                && now_ms() - st.upload_moved >= TRANSFER_STALLED_MS,
            queue_error: st.queue_error.clone(),
            last_submitted_message_id: st.last_submitted.clone(),
            context_usage: st.context_usage,
            limit: client.workspace.limit(&self.chat_id),
            compacting,
            compact_blocked,
            resume_compaction,
            prediction: st.prediction.as_ref().map(|p| p.text.clone()),
            review: review::chip(&st, review::target(client, &self.chat_id).as_ref()),
            staged_comments: review::staged(&st),
            review_revision: review::revision(&st),
            background_shells: zeron_proto::background::shell_tasks(st.session.as_ref()).len(),
            transcript_load,
        };
        let current = self.composer();
        next.revision = current.revision;
        if *current == next {
            return;
        }
        st.composer_revision += 1;
        next.revision = st.composer_revision;
        drop(st);
        let revision = next.revision;
        *write(&self.composer) = Arc::new(next);
        client.events.composer(&self.chat_id, revision);
    }

    fn transcript_load(
        &self,
        client: &Arc<ClientInner>,
        snapshot: &SessionSnapshot,
        row: Option<&crate::workspace::SessionRow>,
        device: Option<&crate::workspace::DeviceView>,
    ) -> TranscriptLoad {
        if client.is_demo() || !snapshot.entries.is_empty() {
            return TranscriptLoad::Ready;
        }
        let attached_at = self.attached_at_ms.load(Ordering::Acquire);
        let room = self.room();
        snapshot::transcript_load(snapshot::LoadInputs {
            has_content: false,
            has_messages: client
                .workspace
                .chat(&self.chat_id)
                .is_some_and(|chat| chat.last_message_at.is_some()),
            network: client.network_online()
                && client.connectivity().state != ConnectivityState::Offline,
            generation: row.map_or(1, |r| r.room_gen),
            room_answered: room.is_some_and(|room| room.answered()),
            host_online: device.is_some_and(|d| d.online),
            waited_too_long: self.view_attached()
                && attached_at > 0
                && now_ms() - attached_at >= LOAD_PATIENCE_MS,
        })
    }

    fn update_state(&self, f: impl FnOnce(&mut CoreState)) {
        f(&mut lock(&self.state));
        if let Ok(client) = self.client() {
            self.recompute_composer(&client);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn set_transfer_progress(&self, progress: Option<f64>) {
        self.update_state(|st| {
            if progress.is_some() {
                st.upload_beat = now_ms();
            }
            if progress != st.transfer_progress {
                st.upload_moved = now_ms();
            }
            st.transfer_progress = progress;
        });
    }

    fn wish(&self, id: &str) {
        self.update_state(|st| {
            st.queue_error = None;
            let row = st.queue.iter().find(|row| row.id == id);
            if let Some(edited_at) = row.filter(|row| row.send_now.is_some()).map(|row| row.edited_at) {
                st.wished.insert(id.to_owned(), edited_at);
            }
        });
    }

    fn last_entry_id(&self) -> Option<String> {
        self.snapshot()
            .entries
            .get(..self.snapshot().transcript_len)
            .and_then(|e| e.last())
            .map(|e| e.id.clone())
    }

    fn queue_command(&self, device_id: &str, payload: SessionCommandPayload) -> Result<String> {
        self.queue_command_as(crate::new_id(), device_id, payload)
    }

    fn queue_command_as(
        &self,
        id: String,
        device_id: &str,
        payload: SessionCommandPayload,
    ) -> Result<String> {
        let now = now_ms();
        let message = matches!(
            payload,
            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
        );
        // A Cloud machine may be asleep for days: its messages wait a week.
        let cloud = self
            .client()
            .ok()
            .and_then(|client| client.workspace.chat(&self.chat_id))
            .is_some_and(|chat| zeron_proto::is_cloud_device(&chat.device_id, ""));
        let entry = SessionCommandEntry {
            id,
            payload,
            issued_by: device_id.to_owned(),
            issued_at: now,
            based_on: self.last_entry_id().map(|turn_id| CommandBasedOn {
                turn_id: Some(turn_id),
                frontier: None,
            }),
            expires_at: Some(now + zeron_doc::command_ttl_ms(cloud)),
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: message.then(|| self.doc.computer_generation()),
        };
        let id = entry.id.clone();
        self.write(|doc| doc.queue_command(&entry))?;
        Ok(id)
    }

    pub(crate) fn release_held(&self, send: &HeldSend, device_id: &str) -> Result<()> {
        match &send.payload.body {
            HeldBody::Command { payload } => {
                let present = self
                    .doc
                    .read_commands()
                    .is_ok_and(|commands| commands.iter().any(|c| c.id == send.id));
                if !present {
                    self.queue_command_as(send.id.clone(), device_id, payload.clone())?;
                }
            }
            HeldBody::Row { item } => {
                let present = self
                    .doc
                    .read_queue()
                    .is_ok_and(|queue| queue.iter().any(|q| q.id == item.id));
                if !present {
                    let mut item = item.clone();
                    item.issued_at = now_ms();
                    self.write(|doc| doc.push_queued(&item))?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn reload_held(&self) {
        let Ok(client) = self.client() else { return };
        let held = client
            .live()
            .and_then(|live| live.store.held_sends_for(&self.chat_id).ok())
            .unwrap_or_default();
        lock(&self.state).held = held;
        self.refresh();
    }

    pub(crate) fn view_attached(&self) -> bool {
        self.view_attached.load(Ordering::Acquire)
    }

    pub(crate) fn touch(&self) {
        self.touched_ms.store(now_ms(), Ordering::Release);
    }

    pub(crate) fn touched_ms(&self) -> i64 {
        self.touched_ms.load(Ordering::Acquire)
    }

    pub(crate) fn has_layout(&self) -> bool {
        lock(&self.layout).is_some()
    }

    pub(crate) fn take_layout(&self) -> Option<Box<dyn Any + Send>> {
        lock(&self.layout).take()
    }

    pub(crate) fn set_token_rate(&self, rate: Option<u32>) {
        let changed = std::mem::replace(&mut lock(&self.state).token_rate, rate) != rate;
        if changed {
            self.schedule_refresh();
        }
    }

    fn follow_token_rate(self: &Arc<Self>, on: bool) {
        let mut slot = lock(&self.rate_watch);
        if let Some(cancel) = slot.take() {
            cancel.cancel();
        }
        if !on {
            drop(slot);
            self.set_token_rate(None);
            return;
        }
        let Ok(client) = self.client() else { return };
        let Some(live) = client.live() else { return };
        let Some(chat) = client.workspace.chat(&self.chat_id) else {
            return;
        };
        let cancel = self.tasks.child_token();
        *slot = Some(cancel.clone());
        drop(slot);
        let weak = Arc::downgrade(self);
        live.relay.follow(
            &client,
            chat.device_id.clone(),
            zeron_rpc::methods::WATCH_TOKEN_RATE,
            serde_json::json!({ "chatId": self.chat_id }),
            cancel,
            move |item| {
                let Some(core) = weak.upgrade() else {
                    return false;
                };
                let rate = item["rate"].as_u64().map(|rate| rate as u32);
                core.set_token_rate(rate);
                true
            },
            |err| matches!(err, zeron_rpc::RpcError::UnknownMethod(_)),
        );
    }
}

fn host_reason(err: ClientError) -> ClientError {
    match err {
        ClientError::HostError(message) => ClientError::HostError(
            message
                .split_once(": ")
                .map_or(message.as_str(), |(_, reason)| reason)
                .to_owned(),
        ),
        other => other,
    }
}

/// Why a queued message didn't go, or didn't come off: the host's own words
/// where it gave any.
fn queue_refusal(err: ClientError) -> String {
    match host_reason(err) {
        ClientError::HostError(reason) if reason.is_empty() => {
            "The chat's computer refused it.".to_owned()
        }
        ClientError::HostError(reason) => capitalized(&reason),
        ClientError::HostUnavailable(_) | ClientError::Network(_) => {
            "Can't reach the chat's computer. Check the connection and try again.".to_owned()
        }
        ClientError::Unsupported(_) => {
            "The chat's computer needs a Zeron update for this.".to_owned()
        }
        other => other.to_string(),
    }
}

fn empty_composer(chat_id: &str) -> ComposerState {
    ComposerState {
        chat_id: chat_id.to_owned(),
        revision: 0,
        title: "New session".into(),
        host: HostInfo {
            device_id: String::new(),
            name: None,
            online: false,
            capabilities: HostCapabilities::default(),
        },
        live: LiveStatus {
            indicator: ChatIndicator::Idle,
            turn_running: false,
            working_since_ms: None,
            streaming: false,
            can_interrupt: false,
            resumable: false,
        },
        queue: Vec::new(),
        pending_sends: Vec::new(),
        send_state: None,
        delivery_degraded: false,
        room: RoomState::default(),
        transfer_progress: None,
        transfer_stalled: false,
        open_input: None,
        queue_error: None,
        last_submitted_message_id: None,
        context_usage: None,
        limit: None,
        compacting: false,
        compact_blocked: None,
        resume_compaction: None,
        prediction: None,
        review: None,
        staged_comments: Vec::new(),
        review_revision: 0,
        background_shells: 0,
        transcript_load: TranscriptLoad::Ready,
    }
}

// A user message this young has not been stopped: its turn has not started yet.
const START_GRACE_MS: i64 = 5_000;

fn just_sent(last: &SessionMessageEntry, now: i64) -> bool {
    last.role == MessageRole::User && (0..START_GRACE_MS).contains(&(now - last.created_at))
}

fn oldest_state(pending: &[PendingSend]) -> Option<SendState> {
    pending.iter().min_by_key(|p| p.sent_at_ms).map(|oldest| {
        if pending.iter().any(|p| p.state == SendState::Failed) {
            SendState::Failed
        } else {
            oldest.state
        }
    })
}

fn queue_item(
    item: &QueuedMessage,
    device_id: &str,
    pending: &HashSet<String>,
    caps: &HostCapabilities,
    held: Option<&str>,
) -> QueueItem {
    let action_pending = pending.contains(&item.id);
    QueueItem {
        id: item.id.clone(),
        text: item.text.clone(),
        visible_text: item
            .engine_sent
            .then(|| zeron_proto::agent_messages::relayed(&item.text))
            .flatten()
            .map_or_else(
                || attachments::queue_visible_text(&item.text, &item.attachments),
                |relay| relay.text.to_owned(),
            ),
        attachments: item.attachments.clone(),
        hold_for_turn_end: item.hold_for_turn_end,
        issued_by: item.issued_by.clone(),
        from_this_device: item.issued_by == device_id,
        issued_at_ms: item.issued_at,
        edited_at_ms: item.edited_at,
        gate: item.delivery_gate.as_ref().map(|gate| match gate {
            QueueDeliveryGate::Editing {
                owner_device_id,
                expires_at_ms,
                ..
            } => QueueGate::Editing {
                owner_device_id: owner_device_id.clone(),
                expires_at_ms: *expires_at_ms,
                mine: owner_device_id == device_id,
            },
            QueueDeliveryGate::ReviewRequired {
                owner_device_id, ..
            } => QueueGate::ReviewRequired {
                owner_device_id: owner_device_id.clone(),
            },
        }),
        action_pending,
        from_label: None,
        primary_action: QueuePrimaryAction::resolve(
            item.delivery_gate.is_some() || action_pending || item.send_now.is_some(),
            caps.queue_actions,
            !item.attachments.is_empty(),
            caps.mid_turn_steering == Some(true),
        ),
        image: item
            .attachments
            .iter()
            .find(|path| zeron_proto::attachment_mentions::is_image_path(path))
            .cloned(),
        waits_label: if item.awaiting_files {
            Some(upload_label(item))
        } else if item.send_now.is_some() {
            Some("Sending".to_owned())
        } else {
            held.map(capitalized)
        },
    }
}

fn capitalized(words: &str) -> String {
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Why the host put a message it had taken into the queue, by message: the words it settled the command with.
fn held_reasons(commands: &[SessionCommandEntry]) -> HashMap<&str, &str> {
    commands
        .iter()
        .filter(|c| c.status == SessionCommandStatus::Applied)
        .filter_map(|c| Some((c.payload.message_id()?, c.resolution.as_deref()?)))
        .collect()
}

/// A mark that comes off a row still queued, and not for an edit, is the host's word that the agent
/// can't take it now.
fn follow_wishes(st: &mut CoreState) {
    let queue = &st.queue;
    let left = &mut st.left_for_later;
    left.retain(|id| queue.iter().any(|row| row.id == *id && row.send_now.is_none()));
    st.wished.retain(|id, edited_at| match queue.iter().find(|row| row.id == *id) {
        Some(row) if row.send_now.is_some() => true,
        Some(row) => {
            if row.edited_at == *edited_at && row.delivery_gate.is_none() {
                left.insert(id.clone());
            }
            false
        }
        None => false,
    });
}

fn upload_label(item: &QueuedMessage) -> String {
    let photos = item
        .attachments
        .iter()
        .all(|path| zeron_proto::attachment_mentions::is_image_path(path));
    let what = match (photos, item.attachments.len() > 1) {
        (true, false) => "photo",
        (true, true) => "photos",
        (false, false) => "file",
        (false, true) => "files",
    };
    let doing = if item.send_now.is_some() {
        "Sending"
    } else {
        "Uploading"
    };
    format!("{doing} {what}")
}

fn unanswered(part: &MessagePart) -> bool {
    matches!(part, MessagePart::Input { questions, resolved: false, .. }
        if !questions.is_empty() && !questions.iter().any(UserInputQuestion::is_consent))
}

fn open_input(
    entries: &[Arc<Entry>],
    commands: &[SessionCommandEntry],
    now: i64,
) -> Option<InputRequest> {
    for entry in entries.iter().rev() {
        for part in entry.message.parts.iter().rev() {
            if let MessagePart::Input {
                request_id,
                questions,
                ..
            } = part
                && unanswered(part)
            {
                return Some(InputRequest {
                    entry_id: entry.id.clone(),
                    request_id: request_id.clone(),
                    questions: questions.clone(),
                    destructive: destructive_approval(questions),
                    answered: sent_answers(commands, now).contains_key(request_id),
                });
            }
        }
    }
    None
}

fn destructive_approval(questions: &[UserInputQuestion]) -> bool {
    const WORDS: &[&str] = &[
        "delete", "remove", "rm", "rmdir", "unlink", "trash", "push", "edit", "multiedit",
        "notebookedit", "write", "modify", "patch", "apply_patch", "drop", "truncate", "shred", "dd",
        "tee", "mv", "move", "cp", "del",
    ];
    const GIT: &[&str] = &["reset", "clean", "checkout", "restore", "stash", "discard"];
    questions.iter().filter(|q| q.approval).any(|q| {
        let text = format!("{} {}", q.header, q.question).to_lowercase();
        let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
        let any = |list: &[&str]| words.iter().any(|word| list.contains(word));
        text.contains("file change")
            || any(WORDS)
            || (any(&["git"]) && (any(GIT) || (any(&["branch"]) && any(&["d"]))))
            || (any(&["sed", "gsed", "perl"]) && edits_in_place(&text))
            || writes_a_file(&text)
    })
}

fn edits_in_place(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        word.starts_with("--in-place") || (word.starts_with('-') && !word.starts_with("--") && word.contains('i'))
    })
}

/// A shell's ">" into anything but another stream or nowhere.
fn writes_a_file(text: &str) -> bool {
    const NOWHERE: &[&str] = &["/dev/null", "/dev/stdout", "/dev/stderr", "/dev/tty", "$null", "nul"];
    text.split('>').skip(1).any(|after| {
        let target = after.trim_start_matches([' ', '\t', '|', '"', '\'']);
        if let Some(stream) = target.strip_prefix('&') {
            return !stream.starts_with(|c: char| c.is_ascii_digit() || c == '-');
        }
        let end = target.find(|c: char| c.is_whitespace() || ";|&()<`\"'".contains(c));
        let target = &target[..end.unwrap_or(target.len())];
        !target.is_empty() && !NOWHERE.contains(&target)
    })
}

/// The `pending://` upload ids a command names.
fn command_uploads(payload: &SessionCommandPayload) -> Vec<String> {
    let refs: Vec<String> = match payload {
        SessionCommandPayload::Run { request, .. } => request.attachments.clone(),
        SessionCommandPayload::Steer { prompt, .. } => attachments::parse_user_message(prompt)
            .images
            .into_iter()
            .map(|image| image.path)
            .collect(),
        _ => Vec::new(),
    };
    refs.iter()
        .filter_map(|r| attachments::parse_pending_ref(r))
        .map(|(upload_id, _)| upload_id.to_owned())
        .collect()
}

fn derive_pending(
    st: &mut CoreState,
    device_id: &str,
    degraded: bool,
    held: bool,
    now: i64,
) -> bool {
    struct Attempt {
        text: String,
        kind: PendingKind,
        first_issued: i64,
        live: bool,
        dead: bool,
        taken: bool,
        asked: bool,
    }
    let mut order: Vec<String> = Vec::new();
    let mut attempts: HashMap<String, Attempt> = HashMap::new();
    for command in &st.commands {
        if command.issued_by != device_id {
            continue;
        }
        let (message_id, text, kind) = match &command.payload {
            SessionCommandPayload::Run {
                request,
                message_id,
            } => (message_id, &request.prompt, PendingKind::Run),
            SessionCommandPayload::Steer {
                prompt,
                message_id: Some(message_id),
            } => (message_id, prompt, PendingKind::Steer),
            _ => continue,
        };
        // The host may have taken it and put it in the queue, which then shows it and says why.
        if st.tracker.contains_id(message_id) || st.queue.iter().any(|row| row.id == *message_id) {
            continue;
        }
        let expired = now >= command.effective_expiry();
        let (live, dead) = match command.status {
            SessionCommandStatus::Pending => (!expired, expired),
            SessionCommandStatus::Applied => (true, false),
            SessionCommandStatus::Rejected
            | SessionCommandStatus::Expired
            | SessionCommandStatus::Superseded => (false, true),
            SessionCommandStatus::Cancelled => continue,
        };
        let attempt = attempts.entry(message_id.clone()).or_insert_with(|| {
            order.push(message_id.clone());
            Attempt {
                text: text.clone(),
                kind,
                first_issued: command.issued_at,
                live: false,
                dead: false,
                taken: false,
                asked: false,
            }
        });
        attempt.live |= live;
        attempt.dead |= dead;
        attempt.taken |= command.status == SessionCommandStatus::Applied;
        attempt.asked |= live && command.status == SessionCommandStatus::Pending;
    }
    let mut next = Vec::with_capacity(order.len() + st.held.len());
    for message_id in order {
        let attempt = &attempts[&message_id];
        if degraded && attempt.live {
            st.grace_started.insert(message_id.clone(), now);
        }
        let started = st
            .grace_started
            .get(&message_id)
            .copied()
            .unwrap_or(attempt.first_issued)
            .max(st.upload_beat);
        let parsed = attachments::parse_user_message(&attempt.text);
        let dead = attempt.dead && !attempt.live;
        let mut state = send_state(started, degraded, dead, now);
        if held && !dead && state == SendState::Failed {
            state = send_state(now, degraded, false, now);
        }
        next.push(PendingSend {
            state,
            lost: state == SendState::Failed && attempt.taken && !attempt.asked,
            message_id,
            text: attempt.text.clone(),
            visible_text: parsed.text,
            images: parsed.images.into_iter().map(|i| i.path).collect(),
            kind: attempt.kind,
            sent_at_ms: attempt.first_issued,
            removable: true,
        });
    }
    for send in &st.held {
        let message_id = send.payload.message_id().unwrap_or(&send.id);
        if st.tracker.contains_id(message_id) || next.iter().any(|p| p.message_id == message_id) {
            continue;
        }
        let parsed = attachments::parse_user_message(send.payload.prompt());
        next.push(PendingSend {
            state: if send.failure.is_some() {
                SendState::Failed
            } else if degraded {
                SendState::Queued
            } else {
                SendState::Sending
            },
            message_id: message_id.to_owned(),
            text: send.payload.prompt().to_owned(),
            visible_text: parsed.text,
            images: parsed.images.into_iter().map(|i| i.path).collect(),
            kind: match &send.payload.body {
                HeldBody::Command {
                    payload: SessionCommandPayload::Steer { .. },
                } => PendingKind::Steer,
                _ => PendingKind::Run,
            },
            sent_at_ms: send.created_at,
            removable: true,
            lost: false,
        });
    }
    let live_ids: HashSet<&str> = next.iter().map(|p| p.message_id.as_str()).collect();
    st.grace_started
        .retain(|id, _| live_ids.contains(id.as_str()));
    let changed = next != st.pending;
    if changed {
        let mut echoes = HashMap::with_capacity(next.len());
        for pending in &next {
            let reuse = st.echoes.get(&pending.message_id).filter(|e| {
                e.echo.as_ref().map(|x| x.state) == Some(pending.state)
                    && matches!(e.message.parts.first(), Some(MessagePart::Text { text, .. }) if *text == pending.text)
            });
            let entry = match reuse {
                Some(entry) => entry.clone(),
                None => {
                    let rev = st.tracker.next_rev();
                    Arc::new(Entry {
                        id: pending.message_id.clone(),
                        rev,
                        message: Arc::new(SessionMessageEntry {
                            id: pending.message_id.clone(),
                            role: MessageRole::User,
                            parts: vec![MessagePart::Text {
                                id: "t0".into(),
                                text: pending.text.clone(),
                            }],
                            created_at: pending.sent_at_ms,
                            device_id: device_id.to_owned(),
                            status: Some(MessageStatus::Complete),
                            continuation_of: None,
                            duration_ms: None,
                            from_chat_id: None,
                            fork_import: false,
                            answers_request_id: None,
                        }),
                        echo: Some(LocalEcho {
                            state: pending.state,
                            sent_at_ms: pending.sent_at_ms,
                        }),
                        append: None,
                    })
                }
            };
            echoes.insert(pending.message_id.clone(), entry);
        }
        st.echoes = echoes;
        st.pending = next;
    }
    changed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MachineWait {
    Up,
    Booting,
    Updating,
    Slow,
}

#[derive(Clone)]
struct LiveFlags {
    working: bool,
    behind: bool,
    catching_up: bool,
    working_since_ms: Option<i64>,
    #[allow(dead_code)]
    cloud_booting: bool,
    token_rate: Option<u32>,
    controls: Arc<ControlSessions>,
    limits_rev: u64,
    compaction: Option<(CompactionWait, i64)>,
    /// Its Cloud machine rebuilt its chat store then (a note until dismissed).
    restored_at_ms: Option<i64>,
}

fn refresh_setup_placeholder(st: &mut CoreState, machine: MachineWait) -> bool {
    let wanted = {
        let transcript = st.tracker.entries();
        let latest_user = st
            .pending
            .iter()
            .rev()
            .find_map(|p| st.echoes.get(&p.message_id))
            .or_else(|| transcript.iter().rev().find(|e| e.role() == MessageRole::User));
        latest_user.filter(|_| machine != MachineWait::Up).and_then(|message| {
            let setup_id = zeron_proto::cloud_setup_entry_id(&message.id);
            let answered = transcript.iter().any(|e| e.id == setup_id)
                || transcript
                    .iter()
                    .position(|e| e.id == message.id)
                    .is_some_and(|ix| ix + 1 < transcript.len());
            let waking = transcript.iter().any(|e| e.role() == MessageRole::Assistant);
            let name = if machine == MachineWait::Updating {
                "Updating the machine"
            } else if machine == MachineWait::Slow {
                "Waking the machine is taking longer than usual"
            } else if waking {
                "Waking the machine"
            } else {
                "Starting a machine"
            };
            (!answered).then(|| (message.id.clone(), setup_id, name, message.message.created_at))
        })
    };
    let next = wanted.map(|(message_id, setup_id, name, created_at)| {
        if let Some(current) = &st.setup_placeholder
            && current.id == setup_id
            && matches!(current.message.parts.first(), Some(MessagePart::Tool { call: zeron_proto::ToolCall::Unknown { name: n, .. }, .. }) if n == name)
        {
            return current.clone();
        }
        Arc::new(Entry {
            id: setup_id.clone(),
            rev: st.tracker.next_rev(),
            message: Arc::new(SessionMessageEntry {
                id: setup_id,
                role: MessageRole::Assistant,
                parts: vec![MessagePart::Tool {
                    id: zeron_proto::cloud_setup_part_id(&message_id, "machine"),
                    call: zeron_proto::ToolCall::Unknown { name: name.into(), input: None },
                    is_error: false,
                    resolved: false,
                    output: None,
                    diff: None,
                    output_ref: None,
                    output_bytes: None,
                    diff_ref: None,
                    diff_stats: None,
                    subagent_ref: None,
                    subagent_status: None,
                    subagent_tail: None,
                    delegate_route: Default::default(),
                    html_render: Default::default(),
                    preview_paths: Vec::new(),
                    exit_code: None,
                    output_truncated: false,
                    output_lines: None,
                    review: None,
                    chats: Vec::new(),
                    privacy_suppressed: false,
                    execution_key: None,
                    called_at_ms: None,
                    script: None,
                }],
                created_at: created_at + 1,
                device_id: String::new(),
                status: Some(MessageStatus::Streaming),
                continuation_of: None,
                duration_ms: None,
                answers_request_id: Default::default(),
                fork_import: Default::default(),
                from_chat_id: Default::default(),
            }),
            echo: None,
            append: None,
        })
    });
    let changed = next.as_ref().map(|e| (&e.id, e.rev)) != st.setup_placeholder.as_ref().map(|e| (&e.id, e.rev));
    st.setup_placeholder = next;
    changed
}

fn sent_answers(
    commands: &[SessionCommandEntry],
    now: i64,
) -> HashMap<String, Vec<UserInputAnswer>> {
    commands
        .iter()
        .filter(|command| match command.status {
            SessionCommandStatus::Pending => now < command.effective_expiry(),
            SessionCommandStatus::Applied => true,
            _ => false,
        })
        .filter_map(|command| match &command.payload {
            SessionCommandPayload::RespondInput {
                request_id,
                answers,
            } => Some((request_id.clone(), answers.clone())),
            _ => None,
        })
        .collect()
}

fn build_snapshot(
    chat_id: &str,
    st: &CoreState,
    change: Option<transcript::TranscriptChange>,
    live: LiveFlags,
    input_answers: Arc<HashMap<String, Vec<UserInputAnswer>>>,
    previous: &SessionSnapshot,
) -> SessionSnapshot {
    let transcript = st.tracker.entries();
    let mut entries: Vec<Arc<Entry>> = Vec::with_capacity(transcript.len() + st.pending.len());
    entries.extend(transcript.iter().cloned());
    let transcript_len = entries.len();
    for pending in &st.pending {
        if let Some(echo) = st.echoes.get(&pending.message_id) {
            entries.push(echo.clone());
        }
    }
    if let Some(placeholder) = &st.setup_placeholder {
        entries.push(placeholder.clone());
    }
    let same_places = previous.entries.len() == entries.len()
        && previous.entries.iter().zip(&entries).all(|(old, new)| Arc::ptr_eq(old, new) || old.id == new.id);
    let index = if same_places {
        previous.index.clone()
    } else {
        Arc::new(entries.iter().enumerate().map(|(i, e)| (e.id.clone(), i)).collect())
    };
    let streaming = transcript.last().is_some_and(|e| e.is_streaming());
    let mut snapshot = SessionSnapshot {
        chat_id: chat_id.to_owned(),
        revision: st.transcript_revision,
        entries,
        transcript_len,
        streaming,
        working: live.working,
        behind: live.behind,
        catching_up: live.catching_up,
        working_since_ms: live.working_since_ms,
        token_rate: live.token_rate,
        controls: live.controls,
        limits_rev: live.limits_rev,
        compaction: live.compaction,
        pending: st.pending.clone(),
        context_usage: st.context_usage,
        hydrated: st.hydrated,
        restored_at_ms: live.restored_at_ms,
        delta: SnapshotDelta::default(),
        index,
        input_answers,
    };
    snapshot.delta = match change {
        Some(change) if change.reset => SnapshotDelta {
            reset: true,
            changed: snapshot.entries.iter().map(|e| e.id.clone()).collect(),
            removed: Vec::new(),
        },
        _ => snapshot.changes_since(previous),
    };
    snapshot
}

#[derive(Debug)]
pub struct SnapshotWatch {
    cancel: tokio_util::sync::CancellationToken,
}

impl Drop for SnapshotWatch {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Clone)]
pub struct SessionHandle {
    pub(crate) core: Arc<SessionCore>,
}

impl std::fmt::Debug for SessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionHandle")
            .field("chat_id", &self.core.chat_id)
            .finish()
    }
}

impl SessionHandle {
    pub fn chat_id(&self) -> &str {
        &self.core.chat_id
    }

    pub fn subagents(&self) -> Vec<crate::SubagentInfo> {
        let entries = self.snapshot().transcript_messages();
        match self.core.client() {
            Ok(client) => crate::subagents::all_subagents(&entries, &self.core.chat_id, &client.workspace.snapshot()),
            Err(_) => crate::subagents::subagents(&entries),
        }
    }

    pub fn snapshot(&self) -> Arc<SessionSnapshot> {
        self.core.snapshot()
    }

    /// Every chat as the registry holds it, and a count that moves on with their waits for a limit.
    /// While both stay the same, so do the chats.
    pub fn workspace_state(&self) -> Option<(Arc<zeron_doc::workspace::WorkspaceState>, u64)> {
        let client = self.core.client().ok()?;
        let limits_rev = client.workspace.limits_rev();
        Some((client.workspace.state().0, limits_rev))
    }

    pub fn export_markdown(&self) -> (String, String) {
        let title = self
            .core
            .client()
            .ok()
            .and_then(|client| client.workspace.chat(&self.core.chat_id))
            .and_then(|chat| chat.title)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "Chat".into());
        let snapshot = self.snapshot();
        let markdown = zeron_doc::transcript_markdown(
            &title,
            snapshot.transcript().iter().map(|entry| entry.message.as_ref()),
        );
        (zeron_doc::export_file_name(&title), markdown)
    }

    /// Stop showing that the chat's Cloud machine rebuilt its chat store
    /// ([`SessionSnapshot::restored_at_ms`]), for every chat on it, until it
    /// rebuilds again. Kept across launches.
    pub fn dismiss_restored_note(&self) {
        let Ok(client) = self.core.client() else { return };
        let device_id = client
            .workspace
            .snapshot()
            .session(&self.core.chat_id)
            .map(|row| row.device_id.clone());
        if let Some(device_id) = device_id {
            client.dismiss_cloud_store_restored(&device_id);
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<SessionSnapshot>> {
        self.core.subscribe()
    }

    pub fn watch(&self, f: impl Fn(Arc<SessionSnapshot>) + Send + Sync + 'static) -> SnapshotWatch {
        let mut rx = self.subscribe();
        let cancel = tokio_util::sync::CancellationToken::new();
        let token = cancel.clone();
        crate::runtime::shared().spawn(async move {
            let first = rx.borrow_and_update().clone();
            f(first);
            loop {
                tokio::select! {
                    _ = token.cancelled() => return,
                    changed = rx.changed() => if changed.is_err() { return },
                }
                let next = rx.borrow_and_update().clone();
                f(next);
            }
        });
        SnapshotWatch { cancel }
    }

    /// What a view leaves for the next one of this chat. It must not hold the chat or the client, which hold it.
    pub fn keep_layout(&self, layout: Box<dyn Any + Send>) {
        let _before = lock(&self.core.layout).replace(layout);
        if let Ok(client) = self.core.client() {
            client.trim_layouts();
        }
    }

    pub fn take_layout(&self) -> Option<Box<dyn Any + Send>> {
        self.core.take_layout()
    }

    pub fn composer(&self) -> Arc<ComposerState> {
        self.core.composer()
    }

    pub fn session_stats(&self) -> Option<zeron_proto::SessionStats> {
        self.core.doc().session_stats()
    }

    /// Tell the client whether a transcript view is on screen (marks seen on
    /// attach; prioritizes this room's sync in live mode).
    pub fn set_view_attached(&self, attached: bool) {
        let was = self.core.view_attached.swap(attached, Ordering::AcqRel);
        self.core.touch();
        if attached && !was {
            self.core.attached_at_ms.store(now_ms(), Ordering::Release);
        }
        if attached
            && !was
            && let Some(room) = self.core.room()
        {
            room.kick();
        }
        if attached != was
            && let Ok(client) = self.core.client()
        {
            self.core.refresh_relay(&client);
            self.core.recompute_composer(&client);
        }
        if attached && !was {
            self.mark_seen();
            if let Ok(client) = self.core.client() {
                self.core.sync_review(&client);
            }
            *lock(&self.core.prediction_watch) = prediction::start(&self.core);
            self.core.doubt_the_text();
            if let Ok(client) = self.core.client() {
                self.core.hear_host_session(&client);
                *lock(&self.core.pages_watch) =
                    crate::attachments::follow_pages(&client, &self.core);
            }
        }
        if !attached && was {
            for watch in [
                &self.core.prediction_watch,
                &self.core.output_watch,
                &self.core.freshness_watch,
                &self.core.pages_watch,
            ] {
                if let Some(watch) = lock(watch).take() {
                    watch.cancel();
                }
            }
            self.core.update_state(|st| {
                st.prediction = None;
                st.session = None;
                st.shell_output = None;
                st.doubt = None;
            });
        }
        if attached != was {
            self.core.follow_token_rate(attached);
            self.core.follow_control(attached);
        }
    }

    pub fn mark_seen(&self) {
        if let Ok(client) = self.core.client() {
            client.mark_seen(&self.core.chat_id);
        }
    }

    pub fn send(&self, request: SendRequest) -> Result<SendOutcome> {
        let staged = self.composer().staged_comments.clone();
        self.send_carrying(request, staged)
    }

    /// A message that isn't the person's draft (a visual's button): the comments they staged stay
    /// for the one they write.
    pub fn send_alone(&self, request: SendRequest) -> Result<SendOutcome> {
        self.send_carrying(request, Vec::new())
    }

    fn send_carrying(
        &self,
        request: SendRequest,
        staged: Vec<zeron_proto::comments::ReviewComment>,
    ) -> Result<SendOutcome> {
        let client = self.core.client()?;
        let chat = client
            .workspace
            .chat(&self.core.chat_id)
            .ok_or_else(|| ClientError::NotFound(self.core.chat_id.clone()))?;
        let composer = self.composer();
        if request.text.trim().is_empty() && request.attachments.is_empty() && staged.is_empty() {
            return Err(ClientError::InvalidArgument("empty message".into()));
        }
        // A turn is running, or a Run of ours is about to start one on a
        // reachable host (don't double-start in that ~RTT window).
        let starting = composer
            .pending_sends
            .iter()
            .any(|p| p.kind == PendingKind::Run && p.state == SendState::Sending);
        let busy = composer.live.turn_running || starting;
        let caps = &composer.host.capabilities;
        if !request.attachments.is_empty()
            && !composer.host.capabilities.queued_attachments
            && !client.is_demo()
        {
            return Err(ClientError::Unsupported(
                "the host is too old for image attachments — update Zeron on it".into(),
            ));
        }
        let via_store = !request.attachments.is_empty()
            && client.live().is_some()
            && zeron_proto::is_cloud_device(&chat.device_id, "")
            && composer.host.capabilities.attachment_store;
        let refs = client.stage_attachments(
            &self.core.chat_id,
            &chat.device_id,
            &request.attachments,
            via_store,
        )?;
        let prompt_text = zeron_proto::comments::with_comments(request.text.trim_end(), &staged);
        let device_id = client.config.device_id.clone();

        // What the agent can do may not have been heard yet: the host then says so if it has to hold the steer.
        let steers = busy
            && request.busy == BusyPolicy::Steer
            && caps.mid_turn_steering != Some(false);
        let steer = steers && refs.is_empty();
        let outcome = if !steer
            && busy
            && caps.message_queue
            && (refs.is_empty() || caps.queue_attachments)
        {
            let text = if refs.is_empty() || caps.clean_attachment_text {
                if prompt_text.is_empty() {
                    attachments::attachment_only_text(&refs).to_owned()
                } else {
                    prompt_text.clone()
                }
            } else {
                attachments::with_attachments(&prompt_text, &refs)
            };
            let id = self.enqueue_inner(
                &device_id,
                &text,
                refs.clone(),
                request.busy == BusyPolicy::Queue,
                (steers && caps.queue_send_now).then_some(QueueSendNow::Steer),
            )?;
            if steers && !caps.queue_send_now {
                self.core.update_state(|st| {
                    st.queue_error = Some(
                        "This computer's Zeron can't steer with a picture yet: your message waits in the queue.".to_owned(),
                    );
                });
            }
            SendOutcome::Queued { queue_id: id }
        } else {
            let content = attachments::with_attachments(&prompt_text, &refs);
            let message_id = crate::new_id();
            if busy {
                self.send_command(
                    &client,
                    &device_id,
                    SessionCommandPayload::Steer {
                        prompt: content,
                        message_id: Some(message_id.clone()),
                    },
                    &refs,
                    via_store,
                )?;
                SendOutcome::Steered { message_id }
            } else {
                let config = chat.config.as_ref();
                let request = RunRequest {
                    prompt: content,
                    harness: config.map(|c| c.harness),
                    model: config.and_then(|c| c.model.clone()),
                    reasoning: config.and_then(|c| c.reasoning),
                    model_options: config.map(|c| c.model_options.clone()).unwrap_or_default(),
                    cwd: chat.cwd.clone().unwrap_or_else(|| "~".into()),
                    sandbox: config.map_or(SandboxLevel::WorkspaceWrite, |c| c.sandbox),
                    auto_approve: false,
                    access: config.map(|c| c.access).unwrap_or_default(),
                    plan: config.is_some_and(|c| c.plan),
                    code_mode: false,
                    zeron_mcp_only: false,
                    resume: None,
                    attachments: refs.clone(),
                    worktree: request.worktree.clone(),
                    mcp: None,
                    branch: None,
                    forked_at: None,
                    computer_control: false,
                    disabled_tools: config.map(|c| c.disabled_tools.clone()).unwrap_or_default(),
                    env: Default::default(),
                    extra_mcp: Vec::new(),
                    system_instructions: None,
                    disable_native_subagents: false,
                };
                self.send_command(
                    &client,
                    &device_id,
                    SessionCommandPayload::Run {
                        request,
                        message_id: message_id.clone(),
                    },
                    &refs,
                    via_store,
                )?;
                SendOutcome::Started { message_id }
            }
        };
        if let SendOutcome::Started { message_id } | SendOutcome::Steered { message_id } = &outcome
        {
            let id = message_id.clone();
            self.core.update_state(|st| st.last_submitted = Some(id));
        }
        self.core.take_staged_comments(&staged);
        self.core.update_state(|st| st.prediction = None);
        client.after_command(&self.core, !refs.is_empty());
        self.core.ask_again();
        Ok(outcome)
    }

    fn send_command(
        &self,
        client: &Arc<ClientInner>,
        device_id: &str,
        payload: SessionCommandPayload,
        refs: &[String],
        via_store: bool,
    ) -> Result<()> {
        if via_store || self.behind_held(client) {
            let id = crate::new_id();
            self.hold(client, &id, HeldBody::Command { payload }, refs)
        } else {
            self.core.queue_command(device_id, payload).map(|_| ())
        }
    }

    fn behind_held(&self, client: &Arc<ClientInner>) -> bool {
        client.live().is_some_and(|live| {
            live.store
                .has_active_held_send(&self.core.chat_id)
                .unwrap_or(false)
        })
    }

    fn hold(
        &self,
        client: &Arc<ClientInner>,
        id: &str,
        body: HeldBody,
        refs: &[String],
    ) -> Result<()> {
        let Some(live) = client.live() else {
            return Err(ClientError::Storage("signed out".into()));
        };
        let payload = HeldPayload {
            body,
            uploads: refs
                .iter()
                .filter_map(|r| attachments::parse_pending_ref(r))
                .map(|(upload_id, file_name)| HeldUpload {
                    upload_id: upload_id.to_owned(),
                    file_name: file_name.to_owned(),
                })
                .filter(|upload| {
                    live.escorts
                        .load(&upload.upload_id)
                        .is_some_and(|(meta, _)| meta.via_store)
                })
                .collect(),
            also_peer: false,
        };
        let message_id = match &payload.body {
            HeldBody::Row { item } => Some(item.id.clone()),
            HeldBody::Command { .. } => payload.message_id().map(str::to_owned),
        };
        if let Some(message_id) = message_id {
            for upload in &payload.uploads {
                live.escorts.keep_for(&upload.upload_id, &message_id);
            }
            if !payload.uploads.is_empty() {
                lock(&self.core.state)
                    .kept
                    .entry(message_id)
                    .or_default()
                    .extend(payload.uploads.iter().map(|u| u.upload_id.clone()));
            }
        }
        live.store
            .hold_send(id, &self.core.chat_id, &payload, now_ms())
            .map_err(|err| ClientError::Storage(err.to_string()))?;
        self.core.reload_held();
        live.held.spawn(client, &self.core.chat_id);
        Ok(())
    }

    pub fn remove_send(&self, message_id: &str) -> Result<bool> {
        let client = self.core.client()?;
        let Some(live) = client.live() else {
            return Ok(false);
        };
        let held = live
            .store
            .held_sends_for(&self.core.chat_id)
            .map_err(|err| ClientError::Storage(err.to_string()))?;
        if let Some(send) = held
            .iter()
            .find(|send| send.payload.message_id() == Some(message_id) || send.id == message_id)
        {
            let removed = live.held.remove(&client, &send.id)?;
            self.core.reload_held();
            return Ok(removed);
        }
        // One the host took is out of our hands, unless it never came to the chat.
        let lost = self
            .snapshot()
            .pending
            .iter()
            .any(|p| p.message_id == message_id && p.state == SendState::Failed);
        let mut removed = false;
        for command in self.core.doc.read_commands().unwrap_or_default() {
            if command.issued_by != client.config.device_id
                || match command.status {
                    SessionCommandStatus::Applied => !lost,
                    status => status == SessionCommandStatus::Cancelled,
                }
            {
                continue;
            }
            let prompt = match &command.payload {
                SessionCommandPayload::Run {
                    request,
                    message_id: id,
                } if id == message_id => &request.prompt,
                SessionCommandPayload::Steer {
                    prompt,
                    message_id: Some(id),
                } if id == message_id => prompt,
                _ => continue,
            };
            self.core.write(|doc| {
                doc.set_command_status(&command.id, SessionCommandStatus::Cancelled, None)
            })?;
            for file in attachments::parse_user_message(prompt).images {
                if let Some((upload_id, _)) = attachments::parse_pending_ref(&file.path) {
                    let left = live.escorts.discard(&self.core.chat_id, upload_id);
                    self.core.set_transfer_progress(left);
                }
            }
            removed = true;
        }
        Ok(removed)
    }


    pub fn interrupt(&self) -> Result<()> {
        let client = self.core.client()?;
        self.core.queue_command(
            &client.config.device_id,
            SessionCommandPayload::Interrupt { teardown: false },
        )?;
        client.after_command(&self.core, false);
        Ok(())
    }

    pub fn respond_input(&self, request_id: &str, answers: Vec<UserInputAnswer>) -> Result<()> {
        let secret = lock(&self.core.state)
            .tracker
            .entries()
            .iter()
            .any(|entry| {
                entry.message.parts.iter().any(|part| {
                    matches!(part, MessagePart::Input { request_id: rid, questions, .. }
                    if rid == request_id && questions.iter().any(UserInputQuestion::is_secret))
                })
            });
        if secret {
            return Err(ClientError::Unsupported(
                "a secret is entered on the Mac that runs the chat".into(),
            ));
        }
        let client = self.core.client()?;
        self.core.queue_command(
            &client.config.device_id,
            SessionCommandPayload::RespondInput {
                request_id: request_id.to_owned(),
                answers,
            },
        )?;
        client.after_command(&self.core, false);
        Ok(())
    }

    pub fn answer_consent(&self, request_id: &str, question_id: &str, label: &str) -> Result<bool> {
        if self.snapshot().input_answers.contains_key(request_id) {
            return Ok(false);
        }
        self.respond_input(
            request_id,
            vec![UserInputAnswer {
                question_id: question_id.to_owned(),
                labels: vec![label.to_owned()],
                note: None,
            }],
        )?;
        Ok(true)
    }

    async fn chat_host_rpc<T: serde::de::DeserializeOwned>(
        &self,
        method: &'static str,
        mut params: serde_json::Value,
    ) -> Result<T> {
        let host = self.composer().host.clone();
        if host.device_id.is_empty() || !host.online {
            return Err(ClientError::HostUnavailable(host.device_id));
        }
        params["chatId"] = self.core.chat_id.clone().into();
        let reply = self
            .core
            .client()?
            .host_rpc(&host.device_id, method, params)
            .await?;
        serde_json::from_value(reply).map_err(|e| ClientError::Internal(e.to_string()))
    }

    pub async fn close_pick_page(&self, title: &str) -> Result<()> {
        let _: serde_json::Value = self
            .chat_host_rpc(zeron_rpc::methods::CLOSE_PICK_PAGE, serde_json::json!({ "title": title }))
            .await?;
        Ok(())
    }

    pub async fn list_terminals(&self) -> Result<Vec<zeron_proto::TerminalInfo>> {
        self.chat_host_rpc(zeron_rpc::methods::LIST_TERMINALS, serde_json::json!({}))
            .await
    }

    pub async fn read_terminal(&self, terminal_id: &str) -> Result<zeron_proto::TerminalScreen> {
        self.chat_host_rpc(
            zeron_rpc::methods::READ_TERMINAL,
            serde_json::json!({ "terminalId": terminal_id, "lines": 400, "styled": true }),
        )
        .await
    }

    fn space_id(&self) -> Result<Option<String>> {
        let client = self.core.client()?;
        Ok(client
            .workspace
            .chat(&self.core.chat_id)
            .and_then(|chat| chat.space_id))
    }

    pub async fn list_project_actions(
        &self,
    ) -> Result<Option<zeron_proto::ProjectActionsSnapshot>> {
        let Some(space_id) = self.space_id()? else {
            return Ok(None);
        };
        self.chat_host_rpc(
            zeron_rpc::methods::LIST_PROJECT_ACTIONS,
            serde_json::json!({ "spaceId": space_id }),
        )
        .await
        .map(Some)
    }

    pub async fn run_project_action(
        &self,
        action_id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<zeron_proto::ProjectActionRun> {
        let space_id = self
            .space_id()?
            .ok_or_else(|| ClientError::InvalidArgument("this chat has no project".into()))?;
        self.chat_host_rpc(
            zeron_rpc::methods::RUN_PROJECT_ACTION,
            serde_json::json!({
                "spaceId": space_id,
                "actionId": action_id,
                "cols": cols,
                "rows": rows,
            }),
        )
        .await
    }

    fn enqueue_inner(
        &self,
        device_id: &str,
        text: &str,
        attachments: Vec<String>,
        hold_for_turn_end: bool,
        send_now: Option<QueueSendNow>,
    ) -> Result<String> {
        let mut item = QueuedMessage::new(crate::new_id(), text, device_id);
        item.attachments = attachments;
        item.hold_for_turn_end = hold_for_turn_end;
        item.send_now = send_now;
        item.issued_at = now_ms();
        item.computer_generation = Some(self.core.doc.computer_generation());
        let id = item.id.clone();
        let client = self.core.client()?;
        let stored = client.live().is_some_and(|live| {
            item.attachments
                .iter()
                .filter_map(|r| attachments::parse_pending_ref(r))
                .any(|(upload_id, _)| {
                    live.escorts
                        .load(upload_id)
                        .is_some_and(|(meta, _)| meta.via_store)
                })
        });
        if stored || self.behind_held(&client) {
            let refs = item.attachments.clone();
            self.hold(&client, &id, HeldBody::Row { item }, &refs)?;
        } else {
            self.core.write(|doc| doc.push_queued(&item))?;
            if send_now.is_some() {
                self.core.wish(&id);
            }
        }
        Ok(id)
    }

    pub fn enqueue(
        &self,
        text: &str,
        attachments: Vec<String>,
        hold_for_turn_end: bool,
    ) -> Result<String> {
        let client = self.core.client()?;
        if text.trim().is_empty() {
            return Err(ClientError::InvalidArgument("empty message".into()));
        }
        let id = self.enqueue_inner(
            &client.config.device_id,
            text,
            attachments,
            hold_for_turn_end,
            None,
        )?;
        client.after_command(&self.core, false);
        Ok(id)
    }

    pub fn move_queued(&self, id: &str, to: usize) -> Result<bool> {
        {
            let st = lock(&self.core.state);
            let row = st.queue.iter().find(|q| q.id == id);
            if row.is_none_or(|r| r.delivery_gate.is_some())
                || st.queue_actions_pending.contains(id)
            {
                return Ok(false);
            }
        }
        let moved = self.core.write(|doc| doc.move_queued(id, to))?;
        if moved && let Ok(client) = self.core.client() {
            client.after_command(&self.core, false);
        }
        Ok(moved)
    }

    pub fn move_queued_by(&self, id: &str, delta: i32) -> Result<bool> {
        let (from, count) = {
            let st = lock(&self.core.state);
            (st.queue.iter().position(|q| q.id == id), st.queue.len())
        };
        let Some(from) = from else { return Ok(false) };
        let to = from as i64 + delta as i64;
        if to < 0 || to >= count as i64 {
            return Ok(false);
        }
        self.move_queued(id, to as usize)
    }

    async fn queue_rpc(
        &self,
        method: &'static str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let client = self.core.client()?;
        let host = self.composer().host.device_id.clone();
        if host.is_empty() {
            return Err(ClientError::HostUnavailable("no host".into()));
        }
        client.host_rpc(&host, method, params).await
    }

    pub async fn begin_queued_edit(&self, id: &str, instance_id: &str) -> QueueEditStart {
        let composer = self.composer();
        if !composer.host.capabilities.queue_edit_lease
            || !composer
                .queue
                .iter()
                .any(|q| q.id == id && !q.action_pending)
        {
            return QueueEditStart::Unavailable;
        }
        let Ok(client) = self.core.client() else {
            return QueueEditStart::Unavailable;
        };
        let reply = self
            .queue_rpc(
                zeron_rpc::methods::BEGIN_QUEUED_MESSAGE_EDIT,
                serde_json::json!({
                    "chatId": self.core.chat_id,
                    "id": id,
                    "editorDeviceId": client.config.device_id,
                    "editorInstanceId": instance_id,
                }),
            )
            .await;
        match reply {
            Ok(value) => match value.get("outcome").and_then(|o| o.as_str()) {
                Some("acquired") => {
                    let field = |k: &str| value.get(k).and_then(|v| v.as_str()).map(str::to_owned);
                    match (
                        field("leaseId"),
                        field("baseTextHash"),
                        value.get("expiresAtMs").and_then(|v| v.as_i64()),
                    ) {
                        (Some(lease_id), Some(base_text_hash), Some(expires_at_ms)) => {
                            QueueEditStart::Acquired(QueueEditLease {
                                row_id: id.to_owned(),
                                lease_id,
                                text: field("text").unwrap_or_default(),
                                base_text_hash,
                                expires_at_ms,
                            })
                        }
                        _ => QueueEditStart::Unavailable,
                    }
                }
                Some("locked") => QueueEditStart::Locked,
                _ => QueueEditStart::Missing,
            },
            Err(_) => QueueEditStart::Unavailable,
        }
    }

    pub async fn renew_queued_edit(&self, lease: &QueueEditLease) -> bool {
        self.queue_rpc(
            zeron_rpc::methods::RENEW_QUEUED_MESSAGE_EDIT,
            serde_json::json!({
                "chatId": self.core.chat_id,
                "id": lease.row_id,
                "leaseId": lease.lease_id,
            }),
        )
        .await
        .is_ok_and(|v| v.get("outcome").and_then(|o| o.as_str()) == Some("renewed"))
    }

    pub async fn finish_queued_edit(
        &self,
        lease: &QueueEditLease,
        action: QueueEditAction,
        text: Option<String>,
    ) -> QueueEditFinish {
        let mut params = serde_json::json!({
            "chatId": self.core.chat_id,
            "id": lease.row_id,
            "leaseId": lease.lease_id,
            "action": action.wire(),
            "expectedTextHash": lease.base_text_hash,
        });
        if let Some(text) = text {
            params["text"] = serde_json::Value::String(text);
        }
        match self
            .queue_rpc(zeron_rpc::methods::FINISH_QUEUED_MESSAGE_EDIT, params)
            .await
        {
            Ok(value) => match value.get("outcome").and_then(|o| o.as_str()) {
                Some("committed" | "cancelled" | "discarded" | "released") => {
                    QueueEditFinish::Finished
                }
                Some("conflict") => QueueEditFinish::Conflict,
                Some("missing") => QueueEditFinish::Missing,
                _ => QueueEditFinish::Lost,
            },
            Err(_) => QueueEditFinish::Unavailable,
        }
    }

    /// Send now, written into the chat for a host that reads it there: it arrives as the message itself
    /// did, and waits with it while the host is away. A call to the host is lost with its link.
    fn wish_sent(&self, id: &str, action: QueueAction) -> Result<bool> {
        let how = match action {
            QueueAction::SendNow => QueueSendNow::Interrupt,
            QueueAction::Steer => QueueSendNow::Steer,
            QueueAction::Remove => return Ok(false),
        };
        let client = self.core.client()?;
        if client.is_demo() || !self.composer().host.capabilities.queue_send_now {
            return Ok(false);
        }
        let marked = self.core.write(|doc| doc.set_queued_send_now(id, Some(how)))?;
        if marked {
            self.core.wish(id);
            client.after_command(&self.core, false);
        }
        Ok(marked)
    }

    async fn queue_action(&self, id: &str, action: QueueAction) -> Result<bool> {
        let send_now = action != QueueAction::Remove;
        {
            let st = lock(&self.core.state);
            let Some(row) = st.queue.iter().find(|q| q.id == id) else {
                return Ok(false);
            };
            if st.queue_actions_pending.contains(id) || (send_now && row.delivery_gate.is_some()) {
                return Ok(false);
            }
        }
        if self.wish_sent(id, action)? {
            return Ok(true);
        }
        self.core.update_state(|st| {
            st.queue_actions_pending.insert(id.to_owned());
            st.queue_error = None;
        });
        let method = match action {
            QueueAction::SendNow => zeron_rpc::methods::SEND_QUEUED_MESSAGE_NOW,
            QueueAction::Steer => zeron_rpc::methods::STEER_QUEUED_MESSAGE_NOW,
            QueueAction::Remove => zeron_rpc::methods::REMOVE_QUEUED_MESSAGE,
        };
        let result = self
            .queue_rpc(
                method,
                serde_json::json!({ "chatId": self.core.chat_id, "id": id }),
            )
            .await;
        let key = if send_now { "sent" } else { "removed" };
        let outcome = match result {
            Ok(value) if value.get(key).and_then(|v| v.as_bool()) == Some(true) => {
                if !send_now {
                    // An older host takes only the row out, and its word may be here before ours.
                    let _ = self.core.write(|doc| {
                        doc.remove_queued(id)?;
                        doc.cancel_sends(&[id])
                    });
                }
                Ok(true)
            }
            Ok(_) => Err("The message may have already left the queue.".to_owned()),
            // The queue travels with the chat: the host takes the row off when that reaches it.
            Err(ClientError::HostUnavailable(_) | ClientError::Network(_))
                if !send_now && self.core.write(|doc| doc.remove_queued(id)).unwrap_or(false) =>
            {
                Ok(true)
            }
            Err(err) => Err(queue_refusal(err)),
        };
        let id = id.to_owned();
        match outcome {
            Ok(done) => {
                self.core.update_state(|st| {
                    st.queue_actions_pending.remove(&id);
                });
                Ok(done)
            }
            Err(message) => {
                self.core.update_state(|st| {
                    st.queue_actions_pending.remove(&id);
                    st.queue_error = Some(message.clone());
                });
                Err(ClientError::HostUnavailable(message))
            }
        }
    }

    pub async fn send_queued_now(&self, id: &str) -> Result<bool> {
        self.queue_action(id, QueueAction::SendNow).await
    }

    pub async fn steer_queued_now(&self, id: &str) -> Result<bool> {
        self.queue_action(id, QueueAction::Steer).await
    }

    /// A row's [`QueuePrimaryAction`], as the desktop resolves it: text never
    /// interrupts the turn (steer / send next); only attachments, which need
    /// a fresh request, send now.
    pub async fn deliver_queued_now(&self, id: &str) -> Result<bool> {
        let action = self
            .composer()
            .queue
            .iter()
            .find(|q| q.id == id)
            .map(|q| q.primary_action);
        match action {
            None => Ok(false),
            Some(None) => {
                let message = "This message can't be sent yet: it is being edited or sent, or its host needs an update.".to_owned();
                self.core
                    .update_state(|st| st.queue_error = Some(message.clone()));
                Err(ClientError::Unsupported(message))
            }
            Some(Some(QueuePrimaryAction::SendNow)) => self.send_queued_now(id).await,
            Some(Some(QueuePrimaryAction::Steer | QueuePrimaryAction::SendNext)) => {
                self.steer_queued_now(id).await
            }
        }
    }

    pub async fn remove_queued(&self, id: &str) -> Result<bool> {
        self.queue_action(id, QueueAction::Remove).await
    }

    pub fn clear_queue_error(&self) {
        self.core.update_state(|st| st.queue_error = None);
    }

    pub async fn fork_from(&self, entry_id: &str) -> Result<String> {
        let chat_id = crate::new_id();
        let reply = self
            .queue_rpc(
                zeron_rpc::methods::FORK_CHAT,
                serde_json::json!({
                    "sourceChatId": self.core.chat_id,
                    "entryId": entry_id,
                    "chatId": chat_id,
                }),
            )
            .await
            .map_err(host_reason)?;
        Ok(reply["id"].as_str().map_or(chat_id, str::to_owned))
    }

    pub async fn rewind_to(&self, entry_id: &str) -> Result<String> {
        let reply = self
            .queue_rpc(
                zeron_rpc::methods::REWIND_CHAT,
                serde_json::json!({ "chatId": self.core.chat_id, "entryId": entry_id }),
            )
            .await
            .map_err(host_reason)?;
        Ok(reply["prompt"].as_str().unwrap_or_default().to_owned())
    }

    pub async fn skill_file(&self, name: &str, path: Option<&str>) -> Result<SkillFile> {
        let path = match path {
            Some(path) => path.to_owned(),
            None => {
                let harness = self
                    .core
                    .client()?
                    .workspace
                    .chat(&self.core.chat_id)
                    .and_then(|chat| chat.config)
                    .map(|config| config.harness)
                    .ok_or_else(|| {
                        ClientError::NotFound(format!("Can't find the file for {name} here"))
                    })?;
                let skills = self
                    .queue_rpc(
                        zeron_rpc::methods::LIST_SKILLS,
                        serde_json::json!({ "harness": harness, "chatId": self.core.chat_id }),
                    )
                    .await?;
                serde_json::from_value::<Option<Vec<zeron_proto::invocation::Skill>>>(skills)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|skill| {
                        skill.name == name
                            && !zeron_proto::invocation::native_skill_identity(&skill.path)
                    })
                    .map(|skill| skill.path)
                    .ok_or_else(|| ClientError::NotFound(format!("No SKILL.md found for {name}")))?
            }
        };
        // An absolute path outside the workspace reads only with the chat named.
        let file = self
            .queue_rpc(
                zeron_rpc::methods::READ_WORKSPACE_FILE,
                serde_json::json!({ "chatId": self.core.chat_id, "path": path }),
            )
            .await
            .map_err(host_reason)?;
        let file: zeron_proto::WorkspaceFileText =
            serde_json::from_value(file).map_err(|err| ClientError::Internal(err.to_string()))?;
        Ok(SkillFile {
            path: file.path,
            text: file.text.unwrap_or_default(),
            truncated: file.truncated,
        })
    }

    // An unanswered harness probe allows it; the host still refuses.
    pub async fn branch_blocked(&self, rewind: bool) -> Option<String> {
        if rewind
            && matches!(
                self.composer().live.indicator,
                ChatIndicator::Working | ChatIndicator::AwaitingInput
            )
        {
            return Some("Stop the running turn before rewinding".into());
        }
        let harness = self
            .core
            .client()
            .ok()?
            .workspace
            .chat(&self.core.chat_id)?
            .config?
            .harness;
        let reply = self
            .queue_rpc(
                zeron_rpc::methods::HARNESS_COMPACTION,
                serde_json::json!({ "harness": harness }),
            )
            .await
            .ok()?;
        let probe: zeron_proto::HarnessCompactionResult = serde_json::from_value(reply).ok()?;
        (!probe.branching)
            .then(|| format!("{} does not support fork or rewind", harness.display_name()))
    }

    /// "Not delivered — tap to retry": restart grace clocks, re-issue dead
    /// attempts (fresh command id, same message id — the host dedupes the
    /// user entry by message id), kick the room, nudge the host.
    pub fn retry_delivery(&self) -> Result<()> {
        let client = self.core.client()?;
        let now = now_ms();
        let device_id = client.config.device_id.clone();
        if let Some(live) = client.live() {
            live.store
                .retry_held_sends(&self.core.chat_id, now)
                .map_err(|err| ClientError::Storage(err.to_string()))?;
            self.core.reload_held();
            live.held.kick();
            live.held.spawn(&client, &self.core.chat_id);
        }
        let (commands, pending_ids) = {
            let mut st = lock(&self.core.state);
            let ids: Vec<String> = st.pending.iter().map(|p| p.message_id.clone()).collect();
            for id in &ids {
                st.grace_started.insert(id.clone(), now);
            }
            (st.commands.clone(), ids)
        };
        let landed = |id: &str| !pending_ids.iter().any(|p| p == id);
        let mut latest_dead: HashMap<String, SessionCommandEntry> = HashMap::new();
        let mut live: HashSet<String> = HashSet::new();
        for command in &commands {
            if command.issued_by != device_id {
                continue;
            }
            let message_id = match &command.payload {
                SessionCommandPayload::Run { message_id, .. } => message_id.clone(),
                SessionCommandPayload::Steer {
                    message_id: Some(message_id),
                    ..
                } => message_id.clone(),
                _ => continue,
            };
            if landed(&message_id) {
                continue;
            }
            let expired = now >= command.effective_expiry();
            match command.status {
                SessionCommandStatus::Pending if !expired => {
                    live.insert(message_id);
                }
                SessionCommandStatus::Applied => {
                    live.insert(message_id);
                }
                SessionCommandStatus::Rejected
                | SessionCommandStatus::Expired
                | SessionCommandStatus::Pending => {
                    let newer = latest_dead
                        .get(&message_id)
                        .is_none_or(|existing| existing.issued_at < command.issued_at);
                    if newer {
                        latest_dead.insert(message_id, command.clone());
                    }
                }
                _ => {}
            }
        }
        for (message_id, attempt) in latest_dead {
            if live.contains(&message_id) {
                continue;
            }
            tracing::info!(chat = %self.core.chat_id, old = %attempt.id, "retry re-issues a dead send attempt");
            let uploads = command_uploads(&attempt.payload);
            let kept = !uploads.is_empty()
                && client
                    .live()
                    .is_some_and(|live| uploads.iter().all(|id| live.escorts.stored(id)));
            if kept {
                let refs: Vec<String> = match &attempt.payload {
                    SessionCommandPayload::Run { request, .. } => request.attachments.clone(),
                    SessionCommandPayload::Steer { prompt, .. } => {
                        attachments::parse_user_message(prompt)
                            .images
                            .into_iter()
                            .map(|image| image.path)
                            .collect()
                    }
                    _ => Vec::new(),
                };
                self.hold(
                    &client,
                    &crate::new_id(),
                    HeldBody::Command {
                        payload: attempt.payload.clone(),
                    },
                    &refs,
                )?;
            } else {
                self.core
                    .queue_command(&device_id, attempt.payload.clone())?;
                if let Some(live) = client.live() {
                    for upload_id in &uploads {
                        live.escorts.send_again(&client, upload_id);
                    }
                }
            }
        }
        self.core.refresh();
        client.after_command(&self.core, true);
        client.kick_room(&self.core.chat_id);
        Ok(())
    }
}

#[cfg(test)]
mod setup_placeholder_tests {
    use super::*;

    fn state_with_pending_send() -> CoreState {
        let mut st = CoreState {
            tracker: Tracker::new(),
            queue: Vec::new(),
            commands: Vec::new(),
            held: Vec::new(),
            kept: HashMap::new(),
            context_usage: None,
            echoes: HashMap::new(),
            setup_placeholder: None,
            pending: Vec::new(),
            grace_started: HashMap::new(),
            upload_beat: 0,
            upload_moved: 0,
            wished: HashMap::new(),
            left_for_later: HashSet::new(),
            queue_actions_pending: HashSet::new(),
            queue_error: None,
            last_submitted: None,
            transfer_progress: None,
            hydrated: true,
            transcript_revision: 0,
            composer_revision: 0,
            token_rate: None,
            control: Default::default(),
            compaction: None,
            compacting: false,
            kept_full_history: None,
            prediction: None,
            session: None,
            shell_output: None,
            review: review::ReviewState::default(),
            walks: HashMap::new(),
            widen: None,
            doubt: None,
            heard_ms: 0,
        };
        let pending = PendingSend {
            message_id: "m1".into(),
            text: "read the readme".into(),
            visible_text: "read the readme".into(),
            images: Vec::new(),
            kind: PendingKind::Run,
            sent_at_ms: 1_000,
            state: crate::connectivity::SendState::Sending,
            removable: false,
            lost: false,
        };
        st.echoes.insert(
            "m1".into(),
            Arc::new(Entry {
                id: "m1".into(),
                rev: 1,
                message: Arc::new(SessionMessageEntry {
                    id: "m1".into(),
                    role: MessageRole::User,
                    parts: vec![MessagePart::Text { id: "t0".into(), text: pending.text.clone() }],
                    created_at: 1_000,
                    device_id: "phone".into(),
                    status: Some(MessageStatus::Complete),
                    continuation_of: None,
                    duration_ms: None,
                    answers_request_id: Default::default(),
                    fork_import: Default::default(),
                    from_chat_id: Default::default(),
                }),
                echo: Some(LocalEcho { state: pending.state, sent_at_ms: 1_000 }),
                append: None,
            }),
        );
        st.pending.push(pending);
        st
    }

    #[test]
    fn a_new_cloud_chat_shows_its_machine_starting_until_the_machine_is_up() {
        let mut st = state_with_pending_send();
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Booting));
        let placeholder = st.setup_placeholder.clone().expect("placeholder under the message");
        assert_eq!(placeholder.id, zeron_proto::cloud_setup_entry_id("m1"));
        assert!(placeholder.is_streaming());
        assert!(matches!(
            placeholder.message.parts.first(),
            Some(MessagePart::Tool { call: zeron_proto::ToolCall::Unknown { name, .. }, .. }) if name == "Starting a machine"
        ));
        assert!(!refresh_setup_placeholder(&mut st, MachineWait::Booting));
        assert!(Arc::ptr_eq(&placeholder, st.setup_placeholder.as_ref().unwrap()));
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Up));
        assert!(st.setup_placeholder.is_none());
    }

    #[test]
    fn a_chat_on_a_machine_that_is_up_shows_no_placeholder() {
        let mut st = state_with_pending_send();
        assert!(!refresh_setup_placeholder(&mut st, MachineWait::Up));
        assert!(st.setup_placeholder.is_none());
    }

    fn step_name(st: &CoreState) -> Option<String> {
        match st.setup_placeholder.as_ref()?.message.parts.first() {
            Some(MessagePart::Tool { call: zeron_proto::ToolCall::Unknown { name, .. }, .. }) => {
                Some(name.clone())
            }
            _ => None,
        }
    }

    #[test]
    fn a_woken_machine_that_updates_before_it_answers_says_so() {
        let mut st = state_with_pending_send();
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Booting));
        assert_eq!(step_name(&st).as_deref(), Some("Starting a machine"));
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Updating));
        assert_eq!(st.setup_placeholder.as_ref().unwrap().id, zeron_proto::cloud_setup_entry_id("m1"));
        assert_eq!(step_name(&st).as_deref(), Some("Updating the machine"));
        assert!(!refresh_setup_placeholder(&mut st, MachineWait::Updating));
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Up));
        assert!(st.setup_placeholder.is_none());
    }

    #[test]
    fn a_wake_taking_longer_than_usual_says_so() {
        let mut st = state_with_pending_send();
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Slow));
        assert_eq!(
            step_name(&st).as_deref(),
            Some("Waking the machine is taking longer than usual")
        );
        assert!(refresh_setup_placeholder(&mut st, MachineWait::Up));
        assert!(st.setup_placeholder.is_none());
    }

    #[test]
    fn a_send_its_machine_updates_for_is_not_failed_for_its_age() {
        let mut st = state_with_pending_send();
        st.pending.clear();
        st.echoes.clear();
        st.commands = vec![zeron_doc::SessionCommandEntry {
            computer_generation: None,
            id: "cmd1".into(),
            payload: SessionCommandPayload::Steer {
                prompt: "read the readme".into(),
                message_id: Some("m1".into()),
            },
            issued_by: "phone".into(),
            issued_at: 1_000,
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
        }];
        let late = 1_000 + crate::connectivity::UNDELIVERED_GRACE_MS + 1;
        derive_pending(&mut st, "phone", false, false, late);
        assert_eq!(st.pending[0].state, SendState::Failed, "late, nothing holds it");
        st.upload_beat = late - 1;
        derive_pending(&mut st, "phone", false, false, late);
        assert_eq!(st.pending[0].state, SendState::Sending, "its upload still moves");
        st.upload_beat = 0;
        derive_pending(&mut st, "phone", false, true, late);
        assert_eq!(st.pending[0].state, SendState::Sending, "its machine updates first");
        st.commands[0].status = SessionCommandStatus::Rejected;
        derive_pending(&mut st, "phone", false, true, late);
        assert_eq!(st.pending[0].state, SendState::Failed);
        assert!(!st.pending[0].lost, "never taken: a retry sends it again");

        // Taken by the host and held there: the queue shows it and says why, not "Not delivered".
        st.commands[0].status = SessionCommandStatus::Applied;
        st.commands[0].resolution = Some("held until the turn ends".into());
        let message = st.commands[0].payload.message_id().unwrap().to_owned();
        st.queue = vec![QueuedMessage::new(message.clone(), "Hello", "mac")];
        derive_pending(&mut st, "phone", false, false, late);
        assert!(st.pending.is_empty());
        let held = held_reasons(&st.commands).get(message.as_str()).copied();
        let row = queue_item(&st.queue[0], "phone", &HashSet::new(), &HostCapabilities::default(), held);
        assert_eq!(row.waits_label.as_deref(), Some("Held until the turn ends"));
        let queue = std::mem::take(&mut st.queue);
        derive_pending(&mut st, "phone", false, false, late);
        assert_eq!(st.pending[0].state, SendState::Failed, "out of the queue and in no chat: lost");
        assert!(st.pending[0].lost, "it may have run: only the person sends it again");
        st.queue = queue;

        let wished = |st: &mut CoreState, mark, edited_at| {
            st.queue[0].send_now = mark;
            st.queue[0].edited_at = edited_at;
            follow_wishes(st);
            st.left_for_later.contains(&message)
        };
        st.wished.insert(message.clone(), None);
        assert!(!wished(&mut st, Some(QueueSendNow::Steer), None), "on its way");
        assert!(wished(&mut st, None, None), "the host took the mark off: it says it waits");
        st.wished.insert(message.clone(), None);
        st.left_for_later.clear();
        assert!(!wished(&mut st, None, Some(5)), "an edit took it off");
    }
}

