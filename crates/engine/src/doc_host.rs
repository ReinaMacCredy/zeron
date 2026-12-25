use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use zeron_doc::{
    CommandBasedOn, CommandDisposition, DocError, EvaluationContext, MessagePart, MessageRole,
    MessageStatus, QueueDeliveryGate, QueueSendNow, QueuedMessage, SessionCommandEntry,
    SessionCommandPayload, SessionCommandStatus, SessionDoc, SessionMessageEntry, SubagentStatus,
    evaluate_command,
};
use zeron_proto::threads::ThreadRecord;
use zeron_proto::{ConversationSourceContext, HarnessId, UserInputAnswer, UserInputQuestion};
use zeron_sync::DocsStore;

use crate::chat2_checkpoint::{CheckpointPost, chat2_checkpoint_parts, post_chat2_checkpoint};
use crate::http_error::describe_http_error;
use crate::project_actions::{
    ProjectActionSetupHandoff, ProjectActionsStore, launch_project_setup_action,
};
use crate::sessions::{SessionsEngine, SteerOutcome};
use crate::today_runs::{Turn, Wait};
use crate::workspace_host::{Place, WorkspaceHost};
use crate::{EngineError, Terminals, new_id, now_ms};

#[path = "doc_host_compare.rs"]
mod compare_host;
#[path = "doc_host_delegation.rs"]
mod delegation;
#[path = "doc_host_merge_queue.rs"]
mod merge_queue_host;
pub use merge_queue_host::{MergeQueueParams, PersonParams};
#[path = "doc_host_pages.rs"]
mod pages;
pub use pages::ShownPages;
#[path = "doc_host_post.rs"]
mod post;
#[path = "doc_host_steps.rs"]
mod steps;
#[path = "doc_host_takeover.rs"]
mod takeover_host;
pub(crate) use post::Post;
pub use takeover_host::SettleDays;
pub use delegation::{DelegateTaskParams, ProfileParams, ResolveFindingsParams, TaskView};

/// Debounce window for local snapshot saves after a doc change.
const SNAPSHOT_DEBOUNCE_MS: u64 = 1_000;
const ROOM_CHECKPOINT_LIMIT: usize = 256 * 1024 * 1024;

fn checkpoint_fits(bytes: usize) -> bool {
    bytes <= ROOM_CHECKPOINT_LIMIT
}

pub const QUEUE_EDIT_LEASE_MS: i64 = 60_000;

const RELAY_NOT_EDITABLE: &str =
    "a message to an agent can't be edited here: remove it and send it again from the agent's tab";

/// A Cloud machine woken on the person's say-so takes a while to boot and read
/// its chat: a waiting message whose clock runs out within this long goes
/// again with a fresh one rather than expire on the way.
const WAKE_BOOT_MARGIN_MS: i64 = 60 * 60 * 1000;

const WARM_DOC_CAP: usize = 12;

const LONG_TRANSCRIPT_BYTES: usize = 1 << 20;

const RESIDENT_BYTES_PER_SNAPSHOT_BYTE: usize = 6;

const DOC_RESIDENT_FLOOR_BYTES: usize = 512 * 1024;

const SYNC_IDLE_MS: i64 = 10_000;
const SYNC_QUANTUM_MS: i64 = 30_000;
#[cfg(test)]
const ACTIVE_SYNC_CAP: usize = 28;
const SYNC_ADMISSION_BATCH: usize = 4;
const SYNC_PASS_SPACING: std::time::Duration = std::time::Duration::from_millis(100);
/// Between passes when only a grace period has to run out.
const SYNC_REST_SPACING: std::time::Duration = std::time::Duration::from_secs(1);
const SYNC_CATCH_UP_QUANTUM_MS: i64 = 300_000;
const REOPEN_REFRESH_SPACING_MS: i64 = 15_000;
const REOPEN_REFRESH_DEADLINE_MS: i64 = 20_000;
const QUIESCE_LEASE: std::time::Duration = std::time::Duration::from_secs(180);

#[cfg(test)]
static SYNC_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncAdmission {
    Join,
    Seed,
}

/// Only ever shrink it: a retry under a larger slice leaves an earlier try's higher seqs staged on the host.
const TRANSFER_CHUNK_B64: usize = 30_000;
/// Slices on their way at once: two keep a slow link busy with no more ahead of a keystroke than one slice
/// of 60 KB was, and four a link that answers quickly.
const TRANSFER_START: usize = 2;
const TRANSFER_PARALLEL: usize = 4;
const TRANSFER_QUICK: std::time::Duration = std::time::Duration::from_secs(1);
const TRANSFER_CHUNK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const TRANSFER_COMMIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const TRANSFER_BACKOFF_BASE: std::time::Duration = std::time::Duration::from_secs(2);
const TRANSFER_BACKOFF_CAP: std::time::Duration = std::time::Duration::from_secs(30);
const ATTACHMENT_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(15 * 60);
const ATTACHMENT_WAIT_MAX_MS: i64 = ATTACHMENT_WAIT_MAX.as_millis() as i64;
const ATTACHMENT_WAIT_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

enum TransferError {
    Transient(String),
    Permanent(String),
}

const ROWS_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
const ROWS_POLL: std::time::Duration = std::time::Duration::from_secs(1);
const RELAY_BACKOFF_BASE: std::time::Duration = std::time::Duration::from_secs(5);
const RELAY_BACKOFF_CAP: std::time::Duration = std::time::Duration::from_secs(30);
const RELAY_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const RELAY_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(15 * 60);
const RELAY_MIN_VERSION: (u64, u64, u64) = (0, 2, 12);

#[derive(Clone)]
pub struct EdgeConfig {
    pub url: String,
    pub token: Arc<dyn zeron_rpc::TokenSource>,
    pub device_id: String,
}

impl std::fmt::Debug for EdgeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeConfig")
            .field("url", &self.url)
            .field("token", &"<provider>")
            .finish()
    }
}

impl EdgeConfig {
    pub fn new(url: impl Into<String>, token: Arc<dyn zeron_rpc::TokenSource>) -> Self {
        Self {
            url: url.into(),
            token,
            device_id: String::new(),
        }
    }

    pub fn with_device(mut self, device_id: impl Into<String>) -> Self {
        self.device_id = device_id.into();
        self
    }

    pub fn with_static_token(url: impl Into<String>, token: impl Into<String>) -> Self {
        Self::new(url, Arc::new(zeron_rpc::StaticToken(token.into())))
    }

    pub async fn bearer(&self) -> Result<String, zeron_rpc::TokenError> {
        self.token.token().await
    }

    pub fn token_changes(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.token.subscribe()
    }

    pub fn room_url(&self, path: impl Into<String>) -> Arc<dyn zeron_sync::UrlProvider> {
        self.room_url_with_host(path, None)
    }

    fn room_url_with_host(
        &self,
        path: impl Into<String>,
        host_device: Option<String>,
    ) -> Arc<dyn zeron_sync::UrlProvider> {
        let ws_base = self.url.replacen("http", "ws", 1);
        Arc::new(EdgeRoomUrl {
            base: format!("{}{}", ws_base.trim_end_matches('/'), path.into()),
            token: self.token.clone(),
            device_id: self.device_id.clone(),
            host_device,
        })
    }
}

struct EdgeRoomUrl {
    base: String,
    token: Arc<dyn zeron_rpc::TokenSource>,
    device_id: String,
    host_device: Option<String>,
}

impl zeron_sync::UrlProvider for EdgeRoomUrl {
    fn url(&self) -> futures::future::BoxFuture<'static, Result<String, zeron_sync::SyncError>> {
        let token = self.token.clone();
        let base = self.base.clone();
        let device = self.device_id.clone();
        let host = self.host_device.clone();
        Box::pin(async move {
            let token = token.token().await.map_err(zeron_sync::SyncError::from)?;
            let mut url = format!("{base}?token={token}");
            if !device.is_empty() {
                url.push_str(&format!("&device={device}"));
            }
            if let Some(host) = host {
                let mut parsed = reqwest::Url::parse(&url)
                    .map_err(|e| zeron_sync::SyncError::Protocol(e.to_string()))?;
                parsed.query_pairs_mut().append_pair("hostDevice", &host);
                url = parsed.into();
            }
            Ok(url)
        })
    }
}

mod relay;
mod slots;
pub use relay::relay_layer_enabled;
use slots::Claim;

#[derive(Debug, Clone)]
pub struct DocHostConfig {
    pub device_id: String,
    pub default_harness: HarnessId,
    pub edge: Option<EdgeConfig>,
}

const MAX_TOOL_SIDECAR_BYTES: usize = 1024 * 1024;

struct QueuedSidecarUpload {
    url: String,
    part_id: String,
    content_type: String,
    rev: u64,
    body: Vec<u8>,
    durable: bool,
    is_tombstone: bool,
}

fn sidecar_tombstone_body(part_id: &str, content_type: &str) -> Vec<u8> {
    if part_id.contains("--sub--") {
        let entry = zeron_doc::SessionMessageEntry {
            id: "redacted".into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Text {
                id: "t0".into(),
                text: "[Transcript withheld: exceeded sidecar size limit]".into(),
            }],
            created_at: 0,
            device_id: String::new(),
            status: Some(zeron_doc::MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        serde_json::to_vec(&vec![entry])
            .unwrap_or_else(|_| b"[]".to_vec())
    } else if part_id.ends_with(".diff") || content_type.starts_with("application/json") {
        b"{}".to_vec()
    } else {
        b"[Output withheld: exceeded sidecar size limit]".to_vec()
    }
}

fn bound_sidecar_body(
    part_id: &str,
    content_type: &str,
    body: Vec<u8>,
    durable: bool,
) -> Option<(Vec<u8>, bool)> {
    if body.len() <= MAX_TOOL_SIDECAR_BYTES {
        return Some((body, false));
    }
    if durable {
        tracing::warn!(
            part_id,
            bytes = body.len(),
            limit = MAX_TOOL_SIDECAR_BYTES,
            "durable sidecar upload exceeded size limit; publishing bounded redacted tombstone"
        );
        Some((sidecar_tombstone_body(part_id, content_type), true))
    } else {
        tracing::warn!(
            part_id,
            bytes = body.len(),
            limit = MAX_TOOL_SIDECAR_BYTES,
            "routine sidecar upload exceeded size limit; skipping"
        );
        None
    }
}

struct SidecarUploadSlot {
    running: bool,
    pending: Option<QueuedSidecarUpload>,
    wake: Arc<tokio::sync::Notify>,
}

impl Default for SidecarUploadSlot {
    fn default() -> Self {
        Self {
            running: false,
            pending: None,
            wake: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

struct DocHostInner {
    store: Arc<DocsStore>,
    config: DocHostConfig,
    delegation_lock: tokio::sync::Mutex<()>,
    starting_peers: Mutex<HashSet<String>>,
    /// `None` while a child's background work runs, then when it drained: its wake turn has a grace to start.
    background_held: Mutex<HashMap<String, Option<chrono::DateTime<chrono::Utc>>>>,
    /// Set-once (first wins), cleared by `shutdown_workers`: sessions and
    /// doc-host reference each other through Arcs, so a retired runtime's
    /// graph only drops once this back-edge is severed.
    sessions: Mutex<Option<SessionsEngine>>,
    quiesced: AtomicBool,
    boot_recovery_finished: AtomicBool,
    quiesce_generation: AtomicU64,
    #[cfg(test)]
    wake_checks: AtomicUsize,
    dispatching: Arc<AtomicUsize>,
    workspace: OnceLock<WorkspaceHost>,
    repos: OnceLock<crate::repos::Repos>,
    project_action_runtime: OnceLock<(ProjectActionsStore, Terminals)>,
    thread_watches: OnceLock<crate::thread_watches::ThreadWatches>,
    shown_pages: OnceLock<ShownPages>,
    takeover: OnceLock<(crate::takeover::Takeover, SettleDays)>,
    merge_queue: OnceLock<(crate::merge_queue::MergeQueue, crate::commands::Commands)>,
    /// Cancels every worker spawned through `spawn_worker` — the loops'
    /// own exit conditions (weak handle death, closed channels) don't cover
    /// runtime replacement, where Edge-capable tasks must stop doing
    /// network work even while something still pins the graph.
    shutdown: CancellationToken,
    edge_disconnected: AtomicBool,
    sync_kick: Arc<tokio::sync::Notify>,
    remote_wake_kick: Arc<tokio::sync::Notify>,
    #[cfg(test)]
    scheduler_passes: AtomicUsize,
    #[cfg(test)]
    remote_wake_scans: AtomicUsize,
    tasks: TaskTracker,
    handles: Mutex<HashMap<String, Arc<ChatDocHandle>>>,
    document_loads: AtomicU64,
    kept_runs: Arc<crate::today_runs::KeptRuns>,
    focus_clock: AtomicU64,
    opening: Mutex<()>,
    seeding: Mutex<HashSet<String>>,
    seed_waiting: Mutex<HashSet<String>>,
    drain_waiting: Mutex<HashSet<String>>,
    sidecar_queue: Mutex<HashMap<String, SidecarUploadSlot>>,
    uploads: OnceLock<crate::uploads::Uploads>,
    connectivity: OnceLock<watch::Sender<zeron_proto::Connectivity>>,
    connectivity_started: AtomicBool,
    workspace_wired: tokio::sync::Notify,
    transfers: watch::Sender<Vec<zeron_proto::TransferProgress>>,
    connectivity_grace: Mutex<DegradeGrace>,
    executing: Mutex<HashSet<String>>,
    links: OnceLock<Arc<zeron_rpc::LinkCache>>,
    http: reqwest::Client,
    held_active: Mutex<HashSet<String>>,
    held_gate: Mutex<()>,
    held_kick: tokio::sync::Notify,
    held_status: watch::Sender<Vec<zeron_proto::HeldSendStatus>>,
    store_looks: Mutex<HashMap<String, attachment_store::StoreLook>>,
    /// How far each upload to another device got, for its retry: the next chunk and when the last was sent.
    push_reached: Mutex<HashMap<String, (u64, i64)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The message ids of the prompts `entry`'s device queued ahead of it:
/// the ones its sender had certainly seen.
fn sends_before(commands: &[SessionCommandEntry], entry: &SessionCommandEntry) -> HashSet<String> {
    let at = commands.iter().position(|c| c.id == entry.id).unwrap_or(0);
    commands[..at]
        .iter()
        .filter(|c| c.issued_by == entry.issued_by)
        .filter_map(|c| match &c.payload {
            SessionCommandPayload::Run { message_id, .. } => Some(message_id.clone()),
            SessionCommandPayload::Steer { message_id, .. } => {
                Some(message_id.clone().unwrap_or_else(|| c.id.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The queued-attachment transfers a command's `pending://` refs imply —
/// shared by the retry escort and the retry re-issue.
fn command_transfers(entry: &SessionCommandEntry) -> Vec<crate::uploads::AttachmentTransfer> {
    let refs: Vec<String> = match &entry.payload {
        SessionCommandPayload::Run { request, .. } => request
            .attachments
            .iter()
            .filter(|p| crate::uploads::is_pending_ref(p))
            .cloned()
            .collect(),
        SessionCommandPayload::Steer { prompt, .. } => crate::uploads::pending_refs_in(prompt),
        _ => Vec::new(),
    };
    refs.iter()
        .filter_map(|r| crate::uploads::parse_pending_ref(r))
        .map(
            |(upload_id, file_name)| crate::uploads::AttachmentTransfer {
                upload_id: upload_id.to_string(),
                file_name: file_name.to_string(),
            },
        )
        .collect()
}

/// `taken` hears of the slices in their order, so what it has counted is there without a gap whatever becomes
/// of the later ones already on their way.
async fn some_at_once<F, E>(
    mut slices: std::ops::Range<u64>,
    send: impl Fn(u64) -> F,
    mut taken: impl FnMut(F::Output) -> Result<(), E>,
) -> Result<(), E>
where
    F: Future,
{
    use futures::{StreamExt, stream::FuturesOrdered};
    let mut on_their_way = FuturesOrdered::new();
    let mut most = TRANSFER_START;
    loop {
        while on_their_way.len() < most
            && let Some(seq) = slices.next()
        {
            let (sent, slice) = (tokio::time::Instant::now(), send(seq));
            on_their_way.push_back(async move { (sent, slice.await) });
        }
        let Some((sent, answer)) = on_their_way.next().await else {
            return Ok(());
        };
        taken(answer)?;
        most = if sent.elapsed() < TRANSFER_QUICK {
            TRANSFER_PARALLEL
        } else {
            TRANSFER_START
        };
    }
}

struct TransferProgressGuard<'a> {
    host: &'a DocHost,
    upload_id: &'a str,
}

impl Drop for TransferProgressGuard<'_> {
    fn drop(&mut self) {
        self.host.transfer_progress_clear(self.upload_id);
    }
}

const DEGRADE_GRACE: std::time::Duration = std::time::Duration::from_secs(4);

const CONNECTIVITY_STEADY: std::time::Duration = std::time::Duration::from_secs(5);
const CONNECTIVITY_SETTLE_TICKS: u32 = 3;

fn connectivity_healthy(posture: &zeron_proto::Connectivity) -> bool {
    use zeron_proto::ConnectivityState as S;
    matches!(posture.state, S::Connected | S::Disabled) && posture.chats.iter().all(|chat| chat.connected)
}

enum GraceKey<'a> {
    OsPath,
    Registry,
    Chat(&'a str),
}

#[derive(Default)]
struct DegradeGrace {
    os_path: Option<std::time::Instant>,
    registry: Option<std::time::Instant>,
    chats: HashMap<String, std::time::Instant>,
}

impl DegradeGrace {
    fn degraded(&mut self, key: GraceKey, raw: bool, now: std::time::Instant) -> bool {
        let slot: &mut Option<std::time::Instant> = match key {
            GraceKey::OsPath => &mut self.os_path,
            GraceKey::Registry => &mut self.registry,
            GraceKey::Chat(id) => {
                if raw && !self.chats.contains_key(id) {
                    self.chats.insert(id.to_string(), now);
                }
                match self.chats.get_mut(id) {
                    Some(_) if !raw => {
                        self.chats.remove(id);
                        return false;
                    }
                    Some(since) => return now.duration_since(*since) >= DEGRADE_GRACE,
                    None => return false,
                }
            }
        };
        if !raw {
            *slot = None;
            return false;
        }
        let since = *slot.get_or_insert(now);
        now.duration_since(since) >= DEGRADE_GRACE
    }

    fn timing(&self) -> bool {
        self.os_path.is_some() || self.registry.is_some() || !self.chats.is_empty()
    }

    fn retain_chats(&mut self, keep: impl Fn(&str) -> bool) {
        self.chats.retain(|id, _| keep(id));
    }
}

struct ChatConnectionSnapshot {
    sync_started: bool,
    sync_requested: bool,
    stats: Option<zeron_sync::ChatStatsSnapshot>,
    delivery_live: bool,
}

impl ChatConnectionSnapshot {
    fn read(handle: &ChatDocHandle) -> Self {
        let sync_started = handle.sync_started.load(Ordering::Acquire);
        let sync_requested = handle.sync_requested.load(Ordering::Acquire);
        let client = lock(&handle.chat2);
        Self {
            sync_started,
            sync_requested,
            stats: client.as_ref().map(|client| client.stats()),
            delivery_live: sync_started
                && client.as_ref().is_some_and(|client| client.delivery_live()),
        }
    }

    fn sync_expected(&self) -> bool {
        self.sync_started || self.sync_requested
    }
}

#[derive(Clone)]
pub struct DocHost {
    inner: Arc<DocHostInner>,
}

#[derive(Clone)]
pub(crate) struct WeakDocHost(Weak<DocHostInner>);

impl WeakDocHost {
    pub(crate) fn upgrade(&self) -> Option<DocHost> {
        self.0.upgrade().map(|inner| DocHost { inner })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueSend {
    NextTurn,
    Steer,
    Interrupt,
}

const ATTACHMENT_ONLY_PROMPT: &str = "See the attached image(s).";
const ATTACHMENT_PROMPT_HEADER: &str = "Attached images (local files — open them to view):";

/// Past the Claude driver's 30 s hold on the stopped turn's status read.
pub(crate) const GOAL_STOP_SETTLE: std::time::Duration = std::time::Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalClear {
    Cleared,
    NoGoal,
    TurnKept,
}

/// A row the person sent, with or without files, rather than Zeron or another chat.
fn from_the_person(item: &QueuedMessage) -> bool {
    item.from_chat_id.is_none()
        && !item.engine_sent
        && item.delegated_tasks.is_empty()
        && item.task_steps.is_empty()
        && item.text != zeron_proto::RESUME_PROMPT
}

fn typed_by_person(item: &QueuedMessage) -> bool {
    item.from_chat_id.is_none()
        && !item.engine_sent
        && item.delegated_tasks.is_empty()
        && item.task_steps.is_empty()
        && item.attachments.is_empty()
}

/// What a harness receives for a message another thread sent: who sent it
/// and how to answer, then the message itself.
fn thread_message_prompt(from_chat_id: &str, from_title: Option<&str>, body: &str) -> String {
    let name = match from_title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(title) => format!("\"{title}\" ({from_chat_id})"),
        None => from_chat_id.to_string(),
    };
    format!(
        "[Message from thread {name}. It is a peer chat, not the user; answer it with \
         send_message_to_thread (threadId {from_chat_id}) if it needs a reply.]\n\n{body}"
    )
}

fn space_on_device(
    workspace: &WorkspaceHost,
    space_id: &str,
    device_id: &str,
) -> Result<zeron_proto::Space, EngineError> {
    let space = workspace
        .space(space_id)?
        .ok_or_else(|| EngineError::Other(format!("no such project: {space_id}")))?;
    if space.device_id != device_id {
        return Err(EngineError::Other(
            "threads can only be created in projects on the same device".into(),
        ));
    }
    Ok(space)
}

/// Task and step rows sync device-local upload paths; another device's paths cannot be sent.
pub(crate) fn images_here(text: &str, images: Vec<String>) -> (String, Vec<String>) {
    let total = images.len();
    let kept: Vec<String> = images
        .into_iter()
        .filter(|path| std::path::Path::new(path).is_file())
        .collect();
    let text = match total - kept.len() {
        0 => text.to_string(),
        1 => format!(
            "{text}\n\n1 image on this task is stored on another device and could not be attached."
        ),
        n => format!(
            "{text}\n\n{n} images on this task are stored on another device and could not be attached."
        ),
    };
    (text, kept)
}

/// Queue rows keep the user's editable text separate from attachment paths.
/// Rebuild the transcript/harness transport only when the row is dispatched.
///
/// Older clients stored the already-expanded prompt in `text`; recognize the
/// exact trailer implied by `attachments` so those rows are not expanded a
/// second time after an upgrade.
pub(crate) fn queued_message_prompt(text: &str, attachments: &[String]) -> String {
    if attachments.is_empty() {
        return text.to_string();
    }
    let refs = attachments
        .iter()
        .map(|path| format!("- {path}"))
        .collect::<Vec<_>>()
        .join("\n");
    let trailer = format!("\n\n{ATTACHMENT_PROMPT_HEADER}\n{refs}");
    let body = text.strip_suffix(&trailer).unwrap_or(text);
    let body = if body.trim().is_empty() {
        ATTACHMENT_ONLY_PROMPT
    } else {
        body
    };
    format!("{body}{trailer}")
}

fn queued_row_text(text: &str, has_files: bool) -> &str {
    if has_files && text.trim().is_empty() {
        ATTACHMENT_ONLY_PROMPT
    } else {
        text
    }
}

fn queue_text_hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Since {
    Quiet,
    Queued,
    Newer,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BeginQueueEditOutcome {
    Acquired {
        lease_id: String,
        text: String,
        attachments: Vec<String>,
        base_text_hash: String,
        expires_at_ms: i64,
    },
    Locked {
        owner_device_id: String,
        expires_at_ms: i64,
    },
    Missing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RenewQueueEditOutcome {
    Renewed { expires_at_ms: i64 },
    Lost,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishQueueEditAction {
    Commit,
    Cancel,
    Discard,
    ReleaseUnchanged,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FinishQueueEditOutcome {
    Committed,
    Cancelled,
    Discarded,
    Released,
    Conflict { current_text: String },
    Lost,
    Missing,
}

#[derive(Clone, Default)]
pub struct TranscriptSnapshot {
    pub entries: Arc<Vec<Arc<SessionMessageEntry>>>,
    pub replay_baseline: Arc<zeron_doc::TranscriptBaseline>,
}

pub struct ChatDocHandle {
    chat_id: String,
    device_id: String,
    doc: Arc<SessionDoc>,
    sync_kick: Arc<tokio::sync::Notify>,
    unwatch_waiter: Arc<AtomicBool>,
    unwatch_cancel: CancellationToken,
    runtime: Option<tokio::runtime::Handle>,
    messages_tx: watch::Sender<TranscriptSnapshot>,
    transcript_import: Mutex<()>,
    transcript_history: Arc<Mutex<crate::transcript_history::TranscriptHistory>>,
    queue_tx: watch::Sender<Vec<QueuedMessage>>,
    changes: watch::Receiver<u64>,
    drain_lock: tokio::sync::Mutex<()>,
    command_drain_lock: tokio::sync::Mutex<()>,
    steered_rows: Mutex<Vec<String>>,
    held_sends: Mutex<HashMap<String, zeron_proto::RunRequest>>,
    /// The turn (by its start) a row waiting for its files was asked to interrupt. In memory: a restart ends that turn.
    interrupts: Mutex<HashMap<String, Option<i64>>>,
    /// Handback rows wait out a settle window so children finishing close together join one row.
    held_handbacks: Mutex<HashMap<String, std::time::Instant>>,
    /// The latest Stop command that has acted. A prompt sent before it that
    /// only executes now (a loaded host, a slow agent) was cancelled by it:
    /// running it would start the stopped work again in a fresh runtime.
    stopped_by: Mutex<Option<String>>,
    queue_paused: AtomicBool,
    queue_frozen_by_recovery: AtomicBool,
    mirror_dirty: AtomicBool,
    last_access: AtomicI64,
    last_focus: AtomicU64,
    sync_focus_served: AtomicU64,
    snapshot_bytes: AtomicUsize,
    room_gen: u32,
    checkpointing: Arc<AtomicBool>,
    retired: AtomicBool,
    chat2: Mutex<Option<zeron_sync::ChatClient>>,
    sync_started: AtomicBool,
    sync_requested: AtomicBool,
    sync_background: AtomicBool,
    sync_last_started: AtomicI64,
    sync_wait_since: AtomicI64,
    sync_displaced: AtomicBool,
    sync_service_until: AtomicI64,
    sync_wake_version: AtomicI64,
    sync_wake_ticket: AtomicU64,
    wake_durable_mark: AtomicU64,
    sync_cancel: Mutex<CancellationToken>,
    writers: Arc<AtomicUsize>,
    pub(crate) persistence: Option<Arc<crate::chat_persistence::ChatPersistence>>,
    chat2_pending_local: Mutex<Vec<PendingLocalUpdate>>,
    relay_import_publish: Mutex<RelayImportPublishState>,
    publication_failed: AtomicBool,
    checkpoint_barrier: AtomicBool,
    checkpoint_barrier_lock: Mutex<()>,
    barrier_wake: Arc<tokio::sync::Notify>,
    checkpoint_too_large_vv: Mutex<Option<loro::VersionVector>>,
    chat2_local_sub: Mutex<Option<loro::Subscription>>,
    relay: Mutex<Option<Arc<relay::ChatRelayState>>>,
    reopen: Mutex<ReopenRefresh>,
    sync_caught_up_logged: AtomicBool,
    sync_caught_up_at: Mutex<Option<tokio::time::Instant>>,
    followers: AtomicUsize,
    followed_since: AtomicI64,
    _sub: loro::Subscription,
}

#[derive(Default)]
struct RelayImportPublishState {
    in_flight: usize,
    deferred: Vec<crate::chat2_host::CappedExport>,
}

pub(crate) struct RelayImportPublishGuard {
    handle: Arc<ChatDocHandle>,
    store: Arc<DocsStore>,
}

impl Drop for RelayImportPublishGuard {
    fn drop(&mut self) {
        loop {
            let batch = {
                let mut state = lock(&self.handle.relay_import_publish);
                if state.in_flight == 1 && !state.deferred.is_empty() {
                    std::mem::take(&mut state.deferred)
                } else {
                    state.in_flight = state.in_flight.saturating_sub(1);
                    return;
                }
            };
            for exported in batch {
                self.handle.publish_local_export(&self.store, exported);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingLocalKind {
    Local,
    Republish,
    Checkpoint,
}

#[derive(Clone)]
struct PendingLocalUpdate {
    batch_id: String,
    bytes: Vec<u8>,
    kind: PendingLocalKind,
}

#[derive(Default)]
struct ReopenRefresh {
    opened: i64,
    asked_at: i64,
    pending: Option<PendingRefresh>,
}

#[derive(Clone, Copy)]
struct PendingRefresh {
    catch_up: u64,
    host: Option<u64>,
    since: i64,
}

struct ResetFlag(Arc<AtomicBool>);
impl Drop for ResetFlag {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct DispatchGuard(Arc<AtomicUsize>);
impl Drop for DispatchGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct DocWriter {
    doc: Arc<SessionDoc>,
    writers: Arc<AtomicUsize>,
    sync_kick: Arc<tokio::sync::Notify>,
}
impl std::ops::Deref for DocWriter {
    type Target = SessionDoc;
    fn deref(&self) -> &Self::Target {
        &self.doc
    }
}
impl Drop for DocWriter {
    fn drop(&mut self) {
        if self.writers.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.sync_kick.notify_one();
        }
    }
}

/// Another device shows this chat, until dropped.
pub(crate) struct ChatFollower(Arc<ChatDocHandle>);
impl Drop for ChatFollower {
    fn drop(&mut self) {
        self.0.followers.fetch_sub(1, Ordering::AcqRel);
        self.0.sync_kick.notify_one();
    }
}
impl Drop for DocHostInner {
    fn drop(&mut self) {
        self.sync_kick.notify_one();
        self.remote_wake_kick.notify_one();
    }
}

async fn changed<T>(rx: &mut Option<watch::Receiver<T>>) -> Option<Result<(), watch::error::RecvError>> {
    match rx {
        Some(rx) => Some(rx.changed().await),
        None => std::future::pending().await,
    }
}

impl Drop for ChatDocHandle {
    fn drop(&mut self) {
        lock(&self.sync_cancel).cancel();
        self.unwatch_cancel.cancel();
    }
}

/// How many prompts end the transcript with no reply under them yet.
pub(crate) fn unanswered_prompts(
    entries: &[impl std::borrow::Borrow<SessionMessageEntry>],
) -> usize {
    entries
        .iter()
        .rev()
        .map(std::borrow::Borrow::borrow)
        .take_while(|entry: &&SessionMessageEntry| entry.role == MessageRole::User)
        .count()
}

pub(crate) fn latest_switch(
    entries: &[impl std::borrow::Borrow<SessionMessageEntry>],
) -> Option<Option<HarnessId>> {
    for entry in entries.iter().rev().map(std::borrow::Borrow::borrow) {
        for part in &entry.parts {
            match part {
                MessagePart::Switch { to_harness, .. } => {
                    return Some(to_harness.as_deref().and_then(HarnessId::from_slug));
                }
                MessagePart::Fork { .. } => return None,
                _ => {}
            }
        }
    }
    None
}

impl ChatDocHandle {
    pub(crate) fn uploadable_updates(&self, pending: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
        match &*lock(&self.relay) {
            Some(state) => state.uploadable(pending),
            None => pending,
        }
    }

    pub(crate) fn republishes_imports(&self) -> bool {
        lock(&self.relay).as_ref().is_some_and(|state| state.republishes_queue_rows())
    }

    pub(crate) fn is_relay_host(&self) -> bool {
        lock(&self.relay).as_ref().is_some_and(|state| state.is_hosting())
    }

    pub(crate) fn has_checkpoint_barrier(&self) -> bool {
        self.checkpoint_barrier.load(Ordering::Acquire)
    }

    pub(crate) fn checkpoint_parked_for_size(&self) -> bool {
        let parked = lock(&self.checkpoint_too_large_vv);
        parked
            .as_ref()
            .is_some_and(|vv| *vv == self.doc.doc().oplog_vv())
    }

    pub(crate) fn park_checkpoint_too_large(&self, vv: loro::VersionVector) {
        let mut parked = lock(&self.checkpoint_too_large_vv);
        if self.doc.doc().oplog_vv() == vv {
            *parked = Some(vv);
        } else {
            *parked = None;
            drop(parked);
            if self.has_checkpoint_barrier() {
                self.barrier_wake.notify_one();
            }
        }
    }

    pub(crate) fn clear_checkpoint_too_large(&self) {
        *lock(&self.checkpoint_too_large_vv) = None;
    }

    pub(crate) fn wake_checkpoint_if_parked_for_size(&self) {
        if !self.has_checkpoint_barrier() {
            return;
        }
        let mut parked = lock(&self.checkpoint_too_large_vv);
        if parked
            .as_ref()
            .is_some_and(|vv| *vv != self.doc.doc().oplog_vv())
        {
            *parked = None;
            drop(parked);
            self.barrier_wake.notify_one();
        }
    }

    pub(crate) fn note_checkpoint_barrier(&self) {
        let _barrier = lock(&self.checkpoint_barrier_lock);
        self.checkpoint_barrier.store(true, Ordering::Release);
        self.barrier_wake.notify_one();
    }

    pub(crate) fn record_durable_rejection(
        &self,
        store: &DocsStore,
        batch_id: &str,
    ) -> Result<(), String> {
        let _barrier = lock(&self.checkpoint_barrier_lock);
        store
            .reject_chat_update(&self.chat_id, batch_id)
            .map_err(|e| e.to_string())?;
        self.checkpoint_barrier.store(true, Ordering::Release);
        self.barrier_wake.notify_one();
        Ok(())
    }

    pub(crate) fn park_undurable_updates(&self, updates: Vec<(String, Vec<u8>)>) {
        if updates.is_empty() {
            return;
        }
        let _barrier = lock(&self.checkpoint_barrier_lock);
        let mut pending = lock(&self.chat2_pending_local);
        let mut parked: Vec<PendingLocalUpdate> = updates
            .into_iter()
            .map(|(batch_id, bytes)| PendingLocalUpdate {
                batch_id,
                bytes,
                kind: PendingLocalKind::Local,
            })
            .collect();
        parked.append(&mut *pending);
        *pending = parked;
        self.publication_failed.store(true, Ordering::Release);
        self.checkpoint_barrier.store(true, Ordering::Release);
        drop(pending);
        self.sync_kick.notify_one();
        self.barrier_wake.notify_one();
    }

    fn select_uploadable_prefix_locked(
        &self,
        store: &DocsStore,
        _barrier: &std::sync::MutexGuard<'_, ()>,
    ) -> Result<(Vec<(String, Vec<u8>)>, bool), String> {
        let (updates, promoted_oversized) =
            crate::chat2_host::select_uploadable_prefix_in_store(store, &self.chat_id)?;
        let still_blocked = promoted_oversized
            || store
                .has_rejected_chat_updates(&self.chat_id)
                .unwrap_or(true)
            || lock(&self.chat2_pending_local)
                .iter()
                .any(|entry| entry.kind == PendingLocalKind::Checkpoint);
        self.checkpoint_barrier
            .store(still_blocked, Ordering::Release);
        if still_blocked {
            self.barrier_wake.notify_one();
        }
        Ok((updates, promoted_oversized))
    }

    pub(crate) fn select_uploadable_prefix(
        &self,
        store: &DocsStore,
    ) -> Result<(Vec<(String, Vec<u8>)>, bool), String> {
        let barrier = lock(&self.checkpoint_barrier_lock);
        self.select_uploadable_prefix_locked(store, &barrier)
    }

    pub(crate) fn release_checkpoint_barrier(&self, store: &DocsStore) {
        let client_guard = lock(&self.chat2);
        let relay_state = lock(&self.relay).clone();
        self.release_checkpoint_barrier_with_client(
            store,
            client_guard.as_ref(),
            relay_state.as_ref(),
        );
    }

    fn release_checkpoint_barrier_with_client(
        &self,
        store: &DocsStore,
        client: Option<&zeron_sync::ChatClient>,
        relay_state: Option<&Arc<relay::ChatRelayState>>,
    ) -> bool {
        loop {
            let epoch_before = client.map(|c| c.rejection_epoch());
            let (pending, promoted_oversized) = {
                let barrier = lock(&self.checkpoint_barrier_lock);
                match self.select_uploadable_prefix_locked(store, &barrier) {
                    Ok(result) => result,
                    Err(_) => return false,
                }
            };
            let Some(client) = client else {
                if promoted_oversized
                    && let Some(state) = relay_state
                {
                    state.publish_oversized_local(&[]);
                }
                return promoted_oversized;
            };
            let uploadable = match relay_state {
                Some(state) => state.uploadable(pending),
                None => pending,
            };
            match client.enqueue_replay_prefix(epoch_before.unwrap_or(0), uploadable) {
                zeron_sync::chat_client::EnqueueReplayResult::Enqueued
                | zeron_sync::chat_client::EnqueueReplayResult::Deferred => {
                    if promoted_oversized {
                        if let Some(state) = relay_state {
                            state.publish_oversized_local(&[]);
                        }
                        client.notify_checkpoint_needed();
                    }
                    return promoted_oversized;
                }
                zeron_sync::chat_client::EnqueueReplayResult::StaleEpoch => continue,
            }
        }
    }

    pub(crate) fn retire_covered_rejections(&self, store: &DocsStore, vv: &loro::VersionVector) {
        let mut retired = false;
        let mut kick_pending = false;
        {
            let _barrier = lock(&self.checkpoint_barrier_lock);
            let mut failed = lock(&self.chat2_pending_local);
            let mut idx = 0;
            while idx < failed.len() {
                let covered = failed[idx].kind == PendingLocalKind::Checkpoint
                    && loro::LoroDoc::decode_import_blob_meta(&failed[idx].bytes, true)
                        .ok()
                        .is_some_and(|meta| vv.includes_vv(&meta.partial_end_vv));
                if covered {
                    failed.remove(idx);
                    retired = true;
                } else {
                    idx += 1;
                }
            }
            if failed.is_empty() {
                self.publication_failed.store(false, Ordering::Release);
            } else if retired {
                kick_pending = true;
            }
            drop(failed);
            if let Ok(rejected) = store.rejected_chat_updates(&self.chat_id) {
                for (batch_id, bytes) in rejected {
                    let covered = loro::LoroDoc::decode_import_blob_meta(&bytes, true)
                        .ok()
                        .is_some_and(|meta| vv.includes_vv(&meta.partial_end_vv));
                    if covered && store.acknowledge_chat_update(&self.chat_id, &batch_id).is_ok() {
                        retired = true;
                    }
                }
            }
        }
        if kick_pending {
            self.sync_kick.notify_one();
        }
        if retired {
            self.release_checkpoint_barrier(store);
        }
    }

    pub(crate) fn retire_rejection_batch_ids(&self, store: &DocsStore, batch_ids: &[String]) {
        if batch_ids.is_empty() {
            return;
        }
        let mut retired_any = false;
        {
            let _barrier = lock(&self.checkpoint_barrier_lock);
            for batch_id in batch_ids {
                match store.acknowledge_chat_update(&self.chat_id, batch_id) {
                    Ok(()) => retired_any = true,
                    Err(err) => {
                        tracing::warn!(%err, "chat2: checkpoint obligation retirement failed; will retry");
                    }
                }
            }
        }
        if retired_any {
            self.release_checkpoint_barrier(store);
        }
    }

    pub(crate) fn republish_chunks(&self, store: &DocsStore, chunks: Vec<Vec<u8>>) {
        if chunks.is_empty() {
            return;
        }
        let client_guard = lock(&self.chat2);
        let Some(client) = &*client_guard else {
            return;
        };
        let relay_state = lock(&self.relay).clone();
        if self.publication_failed.load(Ordering::Acquire) {
            self.flush_pending_local_with_client(store, Some(client), relay_state.as_ref());
        }
        let batches: Vec<(String, Vec<u8>)> = chunks
            .into_iter()
            .map(|bytes| (uuid::Uuid::new_v4().to_string(), bytes))
            .collect();
        if self.publication_failed.load(Ordering::Acquire) {
            let mut pending = lock(&self.chat2_pending_local);
            for (batch_id, bytes) in batches {
                pending.push(PendingLocalUpdate {
                    batch_id,
                    bytes,
                    kind: PendingLocalKind::Republish,
                });
            }
            self.publication_failed.store(true, Ordering::Release);
            drop(pending);
            self.sync_kick.notify_one();
            return;
        }
        match store.enqueue_chat_updates(&self.chat_id, &batches) {
            Ok(()) => {
                let epoch_before = client.rejection_epoch();
                let blocked = {
                    let _barrier = lock(&self.checkpoint_barrier_lock);
                    self.checkpoint_barrier.load(Ordering::Acquire)
                };
                if !blocked
                    && client.enqueue_replay_prefix(epoch_before, batches)
                        == zeron_sync::chat_client::EnqueueReplayResult::StaleEpoch
                {
                    self.release_checkpoint_barrier_with_client(
                        store,
                        Some(client),
                        relay_state.as_ref(),
                    );
                }
            }
            Err(err) => {
                let mut pending = lock(&self.chat2_pending_local);
                for (batch_id, bytes) in batches {
                    pending.push(PendingLocalUpdate {
                        batch_id,
                        bytes,
                        kind: PendingLocalKind::Republish,
                    });
                }
                self.publication_failed.store(true, Ordering::Release);
                drop(pending);
                self.sync_kick.notify_one();
                tracing::error!(chat = %self.chat_id, %err, "chat2: durable outbox write failed");
            }
        }
    }

    pub(crate) fn flush_pending_local_with_client(
        &self,
        store: &DocsStore,
        client: Option<&zeron_sync::ChatClient>,
        relay_state: Option<&Arc<relay::ChatRelayState>>,
    ) {
        let persisted = {
            let _barrier = lock(&self.checkpoint_barrier_lock);
            let mut failed = lock(&self.chat2_pending_local);
            if failed.is_empty() {
                self.publication_failed.store(false, Ordering::Release);
                return;
            }
            let entries: Vec<(&str, &[u8], bool)> = failed
                .iter()
                .map(|entry| {
                    (
                        entry.batch_id.as_str(),
                        entry.bytes.as_slice(),
                        entry.kind == PendingLocalKind::Checkpoint,
                    )
                })
                .collect();
            if store
                .enqueue_chat_outbox_entries(&self.chat_id, &entries)
                .is_err()
            {
                return;
            }
            if failed
                .iter()
                .any(|entry| entry.kind == PendingLocalKind::Checkpoint)
            {
                self.checkpoint_barrier.store(true, Ordering::Release);
                self.barrier_wake.notify_one();
            }
            self.publication_failed.store(false, Ordering::Release);
            std::mem::take(&mut *failed)
        };
        let mut notify_checkpoint = false;
        let mut needs_replay = false;
        for entry in persisted {
            match entry.kind {
                PendingLocalKind::Checkpoint => {
                    if let Some(state) = relay_state {
                        state.publish_oversized_local(&entry.bytes);
                    }
                    notify_checkpoint = true;
                }
                PendingLocalKind::Local => {
                    if relay_state
                        .is_some_and(|state| state.publish_local(&entry.batch_id, &entry.bytes))
                    {
                        continue;
                    }
                    needs_replay = true;
                }
                PendingLocalKind::Republish => {
                    needs_replay = true;
                }
            }
        }
        if needs_replay && client.is_some() {
            self.release_checkpoint_barrier_with_client(store, client, relay_state);
        }
        if notify_checkpoint
            && let Some(client) = client
        {
            client.notify_checkpoint_needed();
        }
    }

    pub(crate) fn begin_relay_import_publish(
        self: &Arc<Self>,
        store: Arc<DocsStore>,
    ) -> RelayImportPublishGuard {
        lock(&self.relay_import_publish).in_flight += 1;
        RelayImportPublishGuard {
            handle: self.clone(),
            store,
        }
    }

    fn publish_local_export(
        &self,
        store: &DocsStore,
        exported: crate::chat2_host::CappedExport,
    ) {
        let client_guard = lock(&self.chat2);
        let relay_state = lock(&self.relay).clone();
        match exported {
            crate::chat2_host::CappedExport::Chunks(chunks) => {
                if self.publication_failed.load(Ordering::Acquire) {
                    self.flush_pending_local_with_client(
                        store,
                        client_guard.as_ref(),
                        relay_state.as_ref(),
                    );
                }
                let batches: Vec<(String, Vec<u8>)> = chunks
                    .into_iter()
                    .map(|bytes| (uuid::Uuid::new_v4().to_string(), bytes))
                    .collect();
                if self.publication_failed.load(Ordering::Acquire) {
                    let mut pending = lock(&self.chat2_pending_local);
                    for (batch_id, bytes) in batches {
                        pending.push(PendingLocalUpdate {
                            batch_id,
                            bytes,
                            kind: PendingLocalKind::Local,
                        });
                    }
                    self.publication_failed.store(true, Ordering::Release);
                    drop(pending);
                    self.sync_kick.notify_one();
                } else {
                    match store.enqueue_chat_updates(&self.chat_id, &batches) {
                        Ok(()) => {
                            let epoch_before = client_guard
                                .as_ref()
                                .map(|client| client.rejection_epoch());
                            let blocked = {
                                let _barrier = lock(&self.checkpoint_barrier_lock);
                                self.checkpoint_barrier.load(Ordering::Acquire)
                            };
                            let mut live_batches = Vec::new();
                            for (batch_id, bytes) in batches {
                                if relay_state.as_ref().is_some_and(|state| {
                                    state.publish_local(&batch_id, &bytes)
                                }) {
                                    continue;
                                }
                                if !blocked {
                                    live_batches.push((batch_id, bytes));
                                }
                            }
                            if !live_batches.is_empty()
                                && let Some(client) = &*client_guard
                                && client.enqueue_replay_prefix(
                                    epoch_before.unwrap_or(0),
                                    live_batches,
                                ) == zeron_sync::chat_client::EnqueueReplayResult::StaleEpoch
                            {
                                self.release_checkpoint_barrier_with_client(
                                    store,
                                    Some(client),
                                    relay_state.as_ref(),
                                );
                            }
                        }
                        Err(err) => {
                            let mut pending = lock(&self.chat2_pending_local);
                            for (batch_id, bytes) in batches {
                                pending.push(PendingLocalUpdate {
                                    batch_id,
                                    bytes,
                                    kind: PendingLocalKind::Local,
                                });
                            }
                            self.publication_failed.store(true, Ordering::Release);
                            drop(pending);
                            self.sync_kick.notify_one();
                            tracing::error!(chat = %self.chat_id, %err, "chat2: durable outbox write failed");
                        }
                    }
                }
            }
            crate::chat2_host::CappedExport::NeedsCheckpoint { blob } => {
                tracing::warn!(
                    chat = %self.chat_id,
                    bytes = blob.len(),
                    "chat2: indivisible local update exceeds row cap; routing to checkpoint recovery"
                );
                self.enqueue_checkpoint_obligation_with_client(
                    store,
                    &client_guard,
                    relay_state.as_ref(),
                    blob,
                );
            }
        }
    }

    pub(crate) fn enqueue_checkpoint_obligation(&self, store: &DocsStore, blob: Vec<u8>) {
        let client_guard = lock(&self.chat2);
        let relay_state = lock(&self.relay).clone();
        self.enqueue_checkpoint_obligation_with_client(
            store,
            &client_guard,
            relay_state.as_ref(),
            blob,
        );
    }

    pub(crate) fn enqueue_checkpoint_obligation_with_client(
        &self,
        store: &DocsStore,
        client_guard: &Option<zeron_sync::ChatClient>,
        relay_state: Option<&Arc<relay::ChatRelayState>>,
        blob: Vec<u8>,
    ) {
        if self.publication_failed.load(Ordering::Acquire) {
            self.flush_pending_local_with_client(store, client_guard.as_ref(), relay_state);
        }
        let batch_id = uuid::Uuid::new_v4().to_string();
        let (persisted, kick_sync) = {
            let _barrier = lock(&self.checkpoint_barrier_lock);
            self.checkpoint_barrier.store(true, Ordering::Release);
            self.barrier_wake.notify_one();
            let mut pending = lock(&self.chat2_pending_local);
            if !pending.is_empty() {
                pending.push(PendingLocalUpdate {
                    batch_id,
                    bytes: blob.clone(),
                    kind: PendingLocalKind::Checkpoint,
                });
                self.publication_failed.store(true, Ordering::Release);
                (false, true)
            } else {
                drop(pending);
                match store.enqueue_rejected_chat_update(&self.chat_id, &batch_id, &blob) {
                    Ok(()) => (true, false),
                    Err(err) => {
                        let mut pending = lock(&self.chat2_pending_local);
                        pending.push(PendingLocalUpdate {
                            batch_id,
                            bytes: blob.clone(),
                            kind: PendingLocalKind::Checkpoint,
                        });
                        self.publication_failed.store(true, Ordering::Release);
                        drop(pending);
                        tracing::error!(
                            chat = %self.chat_id,
                            %err,
                            "chat2: durable checkpoint obligation write failed"
                        );
                        (false, true)
                    }
                }
            }
        };
        if kick_sync {
            self.sync_kick.notify_one();
        }
        if persisted {
            if let Some(state) = relay_state {
                state.publish_oversized_local(&blob);
            }
            if let Some(client) = client_guard {
                client.notify_checkpoint_needed();
            }
        }
    }

    pub(crate) fn continues_with_sent_message(&self) -> bool {
        let in_flight = self.doc.read_commands().is_ok_and(|commands| {
            let pending: Vec<&str> = commands
                .iter()
                .filter(|c| c.status == SessionCommandStatus::Pending)
                .filter_map(|c| match &c.payload {
                    SessionCommandPayload::Run { message_id, .. } => Some(message_id.as_str()),
                    SessionCommandPayload::Steer { message_id, .. } => {
                        Some(message_id.as_deref().unwrap_or(c.id.as_str()))
                    }
                    _ => None,
                })
                .collect();
            !pending.is_empty()
                && self.doc.read_entries_shared().is_ok_and(|entries| {
                    pending
                        .iter()
                        .any(|id| !entries.iter().any(|e| e.id == *id))
                })
        });
        if in_flight {
            return true;
        }
        if self.queue_paused.load(Ordering::Acquire) {
            return false;
        }
        let Ok(Some(head)) = self.doc.read_queue().map(|q| q.into_iter().next()) else {
            return false;
        };
        head.delivery_gate.is_none()
            && (lock(&self.held_sends).contains_key(&head.id)
                || lock(&self.steered_rows).contains(&head.id))
    }

    fn sync_protected(&self) -> bool {
        self.messages_tx.receiver_count() > 0
            || self.queue_tx.receiver_count() > 0
            || self.writers.load(Ordering::Acquire) > 0
    }

    /// Since when another device shows this chat. An app too old to say so is
    /// only noticed by what it sends into the room.
    fn followed_since(&self) -> Option<i64> {
        if self.followers.load(Ordering::Acquire) == 0 && !self.hears_a_peer() {
            self.followed_since.store(0, Ordering::Release);
            return None;
        }
        let now = now_ms();
        let known =
            self.followed_since
                .compare_exchange(0, now, Ordering::AcqRel, Ordering::Acquire);
        Some(known.map_or_else(|since| since, |_| now))
    }

    pub fn chat_id(&self) -> &str {
        &self.chat_id
    }

    pub(crate) fn commit_voice(
        &self,
        transcript: &zeron_proto::voice::VoiceTranscript,
    ) -> Result<Option<String>, EngineError> {
        let _owner = lock(&self.transcript_import);
        zeron_doc::voice::commit_voice_transcript(
            &self.doc,
            transcript,
            &self.device_id,
            chrono::Utc::now().timestamp_millis(),
        )
        .map_err(EngineError::from)
    }

    pub fn doc(&self) -> &SessionDoc {
        &self.doc
    }

    pub fn writer(&self) -> DocWriter {
        self.writers.fetch_add(1, Ordering::AcqRel);
        DocWriter {
            doc: self.doc.clone(),
            writers: self.writers.clone(),
            sync_kick: self.sync_kick.clone(),
        }
    }

    pub fn doc_arc(&self) -> Arc<SessionDoc> {
        self.doc.clone()
    }

    pub fn watch_messages(&self) -> watch::Receiver<TranscriptSnapshot> {
        self.touch();
        if let Some(chat2) = lock(&self.chat2).as_ref() {
            chat2.probe();
        }
        let _import = lock(&self.transcript_import);
        let rx = {
            if self.messages_tx.receiver_count() == 0 {
                *lock(&self.transcript_history) = Default::default();
            }
            self.messages_tx.subscribe()
        };
        self.note_viewer();
        self.doc.set_keep_read_cache(true);
        if self.mirror_dirty.load(Ordering::Acquire) {
            self.publish_messages_locked();
        }
        rx
    }

    pub fn watch_queue(&self) -> watch::Receiver<Vec<QueuedMessage>> {
        self.touch();
        let rx = self.queue_tx.subscribe();
        self.note_viewer();
        self.publish_queue();
        rx
    }

    fn note_viewer(&self) {
        let Some(runtime) = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.runtime.clone())
        else {
            return;
        };
        if self.unwatch_waiter.swap(true, Ordering::AcqRel) {
            return;
        }
        let (messages, queue) = (self.messages_tx.clone(), self.queue_tx.clone());
        let (waiter, kick) = (self.unwatch_waiter.clone(), self.sync_kick.clone());
        let gone = self.unwatch_cancel.clone();
        runtime.spawn(async move {
            loop {
                tokio::select! {
                    _ = gone.cancelled() => return,
                    _ = async { messages.closed().await; queue.closed().await } => {}
                }
                waiter.store(false, Ordering::Release);
                kick.notify_one();
                if (messages.receiver_count() > 0 || queue.receiver_count() > 0)
                    && !waiter.swap(true, Ordering::AcqRel)
                {
                    continue;
                }
                break;
            }
        });
    }

    fn steer_slot(&self, id: &str) -> Result<usize, DocError> {
        let mut steered = lock(&self.steered_rows);
        let queue = self.doc.read_queue()?;
        steered.retain(|row| queue.iter().any(|q| &q.id == row));
        let slot = queue
            .iter()
            .take_while(|row| steered.contains(&row.id))
            .count();
        steered.push(id.to_string());
        Ok(slot)
    }

    fn hold_handback(&self, row_id: &str) {
        let until = std::time::Instant::now() + delegation::handback_settle();
        lock(&self.held_handbacks).insert(row_id.to_string(), until);
    }

    fn handback_held(&self, row_id: &str) -> bool {
        let now = std::time::Instant::now();
        let mut held = lock(&self.held_handbacks);
        held.retain(|_, until| *until > now);
        held.contains_key(row_id)
    }

    fn publish_queue(&self) {
        match self.doc.read_queue() {
            Ok(items) => {
                self.queue_tx.send_if_modified(|slot| {
                    if *slot == items {
                        false
                    } else {
                        *slot = items;
                        true
                    }
                });
            }
            Err(err) => {
                tracing::warn!(chat = %self.chat_id, error = %err, "queue read failed");
            }
        }
    }

    fn touch(&self) {
        self.last_access.store(now_ms(), Ordering::Relaxed);
    }

    // Evicted before admission, a copy loses its sync request and its reader keeps a stale copy.
    fn awaits_sync_admission(&self) -> bool {
        self.sync_requested.load(Ordering::Acquire)
            && !self.sync_background.load(Ordering::Acquire)
            && !self.sync_started.load(Ordering::Acquire)
            && self.sync_wait_since.load(Ordering::Acquire) != 0
            && now_ms() - self.last_access.load(Ordering::Relaxed) < SYNC_IDLE_MS
    }

    pub fn connected(&self) -> bool {
        lock(&self.chat2).is_some()
    }

    pub fn write_user_message(
        &self,
        message_id: &str,
        text: &str,
        created_at: i64,
    ) -> Result<(), DocError> {
        self.write_user_message_from(message_id, text, created_at, None)
    }

    /// [`Self::write_user_message`] with the sending thread stamped on the
    /// entry (thread tools): the transcript shows who wrote it, the text
    /// stays exactly what was sent.
    pub fn write_user_message_from(
        &self,
        message_id: &str,
        text: &str,
        created_at: i64,
        from_chat_id: Option<&str>,
    ) -> Result<(), DocError> {
        if self.doc.read_entries_shared()?.iter().any(|e| e.id == message_id) {
            return Ok(());
        }
        self.doc.push_message(&SessionMessageEntry {
            id: message_id.to_string(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.to_string(),
            }],
            created_at,
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: from_chat_id.map(str::to_string),
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
    }

    pub fn write_input_answer(
        &self,
        message_id: &str,
        text: &str,
        created_at: i64,
        request_id: &str,
    ) -> Result<(), DocError> {
        self.doc.push_message(&SessionMessageEntry {
            id: message_id.to_string(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.to_string(),
            }],
            created_at,
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: Some(request_id.to_string()),
            duration_ms: None,
        })
    }

    /// Append a host-written `system` entry (the compaction boundary marker).
    pub fn write_system_message(
        &self,
        message_id: &str,
        text: &str,
        created_at: i64,
    ) -> Result<(), DocError> {
        self.write_system_note(message_id, text, None, created_at)
    }

    /// [`Self::write_system_message`] with an optional second text part: the
    /// transcript renders a system entry's first text part as the divider
    /// label and any second one as the hover hint behind its info glyph.
    pub fn write_system_note(
        &self,
        message_id: &str,
        text: &str,
        hint: Option<&str>,
        created_at: i64,
    ) -> Result<(), DocError> {
        self.write_system_note_with(message_id, text, hint, None, created_at)
    }

    /// Published at once: no run drains these commits.
    pub fn update_record_part(
        &self,
        message_id: &str,
        part: &MessagePart,
    ) -> Result<bool, DocError> {
        let updated = self.doc.update_record_part(message_id, part)?;
        self.publish_messages_if_watched();
        Ok(updated)
    }

    /// [`Self::write_system_note`] carrying the provider-switch packet: the
    /// conversation as text that the next harness will receive on its first
    /// turn, shown under the divider from the moment of the switch.
    pub fn write_system_note_with(
        &self,
        message_id: &str,
        text: &str,
        hint: Option<&str>,
        handoff: Option<(zeron_proto::HarnessId, &str, zeron_doc::HandoffRoute)>,
        created_at: i64,
    ) -> Result<(), DocError> {
        let mut parts = vec![MessagePart::Text {
            id: "t0".into(),
            text: text.to_string(),
        }];
        if let Some(hint) = hint {
            parts.push(MessagePart::Text {
                id: "t1".into(),
                text: hint.to_string(),
            });
        }
        if let Some((harness, packet, route)) = handoff {
            parts.push(MessagePart::Handoff {
                id: format!("{message_id}-handoff"),
                harness,
                text: packet.to_string(),
                route,
            });
        }
        self.doc.push_message(&SessionMessageEntry {
            id: message_id.to_string(),
            role: MessageRole::System,
            parts,
            created_at,
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
    }

    /// A Tandem hand-off's divider: its words for older readers, then the record.
    pub fn write_tandem(
        &self,
        message_id: &str,
        record: &zeron_proto::tandem::TandemRecord,
        created_at: i64,
    ) -> Result<(), DocError> {
        let part = MessagePart::Tandem {
            id: format!("{message_id}-tandem"),
            record: record.clone(),
        };
        self.write_labelled(message_id, record.label(), part, created_at)
    }

    pub fn write_tandem_start(
        &self,
        record: zeron_proto::tandem::TandemStart,
        created_at: i64,
    ) -> Result<(), DocError> {
        let message_id = new_id();
        let label = record.label();
        let part = MessagePart::TandemStart {
            id: format!("{message_id}-tandem"),
            record,
        };
        self.write_labelled(&message_id, label, part, created_at)
    }

    /// A system entry: its words for older readers, then the part that says the same.
    fn write_labelled(
        &self,
        message_id: &str,
        label: String,
        part: MessagePart,
        created_at: i64,
    ) -> Result<(), DocError> {
        self.doc.push_message(&SessionMessageEntry {
            id: message_id.to_string(),
            role: MessageRole::System,
            parts: vec![
                MessagePart::Text {
                    id: "t0".into(),
                    text: label,
                },
                part,
            ],
            created_at,
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
    }

    pub fn write_provider_switch(
        &self,
        from: (HarnessId, &str),
        to: (HarnessId, &str),
        created_at: i64,
        before_message_id: Option<&str>,
    ) -> Result<bool, DocError> {
        let ((from_id, from), (to_id, to)) = (from, to);
        let entries = self.doc.read_entries_shared()?;
        if entries.is_empty() {
            return Ok(false);
        }
        if latest_switch(&entries) == Some(Some(to_id)) {
            return Ok(false);
        }
        let id = format!("switch:{created_at}");
        let before = match before_message_id {
            Some(msg_id) => entries
                .iter()
                .rposition(|entry| entry.id == msg_id)
                .map_or(0, |ix| entries.len() - ix),
            None => unanswered_prompts(&entries),
        };
        self.doc.insert_message_before_last(before, &SessionMessageEntry {
            id: id.clone(),
            role: MessageRole::System,
            parts: vec![MessagePart::Switch {
                id,
                from: from.to_string(),
                to: to.to_string(),
                from_harness: Some(from_id.as_str().to_owned()),
                to_harness: Some(to_id.as_str().to_owned()),
            }],
            created_at,
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: Default::default(),
            fork_import: Default::default(),
            from_chat_id: Default::default(),
        })?;
        self.doc.mark_provider_switched()?;
        Ok(true)
    }

    pub fn mark_abandoned_streams(&self, note: &str) -> Result<Vec<(String, i64)>, DocError> {
        let mut stamped = Vec::new();
        let mut chips_changed = false;
        for entry in self.doc.read_entries_shared()? {
            if entry.role != MessageRole::Assistant || entry.device_id != self.device_id {
                continue;
            }
            for part in &entry.parts {
                if let MessagePart::Tool {
                    id,
                    subagent_status: Some(SubagentStatus::Running),
                    ..
                } = part
                {
                    chips_changed |=
                        self.doc
                            .update_subagent_chip(id, None, Some("failed"), None)?;
                }
            }
            if entry.status == Some(MessageStatus::Streaming)
                && self
                    .doc
                    .set_message_status(&entry.id, MessageStatus::Aborted)?
            {
                let part_id = format!("{}-recovery", entry.id);
                if let Err(err) = self.doc.append_error_part(&entry.id, &part_id, note) {
                    tracing::warn!(chat = %self.chat_id, error = %err, "recovery note append failed");
                }
                stamped.push((entry.id.clone(), entry.created_at));
            }
        }
        if chips_changed || !stamped.is_empty() {
            self.publish_messages();
        }
        Ok(stamped)
    }

    pub fn note_turn_failure(&self, key: &str, note: &str) -> Result<(), DocError> {
        let id = format!("{key}-interrupted");
        if self.doc.read_entries_shared()?.iter().any(|entry| entry.id == id) {
            return Ok(());
        }
        self.doc.push_message(&SessionMessageEntry {
            id: id.clone(),
            role: MessageRole::Assistant,
            parts: Vec::new(),
            created_at: now_ms(),
            device_id: self.device_id.clone(),
            status: Some(MessageStatus::Aborted),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })?;
        self.doc
            .append_error_part(&id, &format!("{id}-note"), note)?;
        self.publish_messages();
        Ok(())
    }

    pub(crate) fn publish_messages(&self) {
        let _import = lock(&self.transcript_import);
        self.publish_messages_locked();
    }

    fn publish_messages_locked(&self) {
        self.mirror_dirty.store(false, Ordering::Release);
        match self.doc.read_entries_shared() {
            Ok(entries) => {
                let replay_baseline =
                    lock(&self.transcript_history).snapshot(self.doc.doc(), &entries);
                let joined = zeron_doc::join_continuation_shared(entries);
                self.messages_tx.send_replace(TranscriptSnapshot {
                    entries: Arc::new(joined),
                    replay_baseline: replay_baseline.clone(),
                });
            }
            Err(err) => {
                tracing::warn!(chat = %self.chat_id, error = %err, "transcript read failed");
            }
        }
    }

    pub(crate) fn import_transcript<T>(&self, import: impl FnOnce() -> T) -> T {
        let _guard = lock(&self.transcript_import);
        import()
    }

    fn publish_messages_if_watched(&self) {
        let _import = lock(&self.transcript_import);
        if self.messages_tx.receiver_count() == 0 {
            self.mirror_dirty.store(true, Ordering::Release);
            self.messages_tx.send_replace(TranscriptSnapshot::default());
            self.doc.set_keep_read_cache(false);
            *lock(&self.transcript_history) = Default::default();
        } else {
            self.publish_messages_locked();
        }
    }

    pub(crate) fn transcript_is_long(&self) -> bool {
        let bytes = self
            .snapshot_bytes
            .load(Ordering::Relaxed)
            .max(self.persistence.as_ref().map_or(0, |p| p.snapshot_bytes()));
        bytes >= LONG_TRANSCRIPT_BYTES
    }

    fn resident_estimate(&self) -> usize {
        let bytes = self
            .snapshot_bytes
            .load(Ordering::Relaxed)
            .max(self.persistence.as_ref().map_or(0, |p| p.snapshot_bytes()));
        (bytes * RESIDENT_BYTES_PER_SNAPSHOT_BYTE).max(DOC_RESIDENT_FLOOR_BYTES)
            + self.doc.cached_bytes()
    }
}

impl DocHost {
    pub(crate) fn downgrade(&self) -> WeakDocHost {
        WeakDocHost(Arc::downgrade(&self.inner))
    }

    pub fn new(store: Arc<DocsStore>, config: DocHostConfig) -> Self {
        let host = Self {
            inner: Arc::new(DocHostInner {
                store,
                config,
                delegation_lock: tokio::sync::Mutex::new(()),
                starting_peers: Mutex::default(),
                background_held: Mutex::default(),
                sessions: Mutex::new(None),
                quiesced: AtomicBool::new(false),
                boot_recovery_finished: AtomicBool::new(false),
                quiesce_generation: AtomicU64::new(0),
                #[cfg(test)]
                wake_checks: AtomicUsize::new(0),
                dispatching: Arc::new(AtomicUsize::new(0)),
                workspace: OnceLock::new(),
                repos: OnceLock::new(),
                project_action_runtime: OnceLock::new(),
                thread_watches: OnceLock::new(),
                shown_pages: OnceLock::new(),
                takeover: OnceLock::new(),
                merge_queue: OnceLock::new(),
                shutdown: CancellationToken::new(),
                edge_disconnected: AtomicBool::new(false),
                sync_kick: Arc::new(tokio::sync::Notify::new()),
                remote_wake_kick: Arc::new(tokio::sync::Notify::new()),
                #[cfg(test)]
                scheduler_passes: AtomicUsize::new(0),
                #[cfg(test)]
                remote_wake_scans: AtomicUsize::new(0),
                tasks: TaskTracker::new(),
                handles: Mutex::new(HashMap::new()),
                document_loads: AtomicU64::new(0),
                kept_runs: Arc::default(),
                focus_clock: AtomicU64::new(0),
                opening: Mutex::new(()),
                seeding: Mutex::new(HashSet::new()),
                seed_waiting: Mutex::new(HashSet::new()),
                drain_waiting: Mutex::new(HashSet::new()),
                sidecar_queue: Mutex::new(HashMap::new()),
                uploads: OnceLock::new(),
                connectivity: OnceLock::new(),
                connectivity_started: AtomicBool::new(false),
                workspace_wired: tokio::sync::Notify::new(),
                transfers: watch::channel(Vec::new()).0,
                held_active: Mutex::new(HashSet::new()),
                held_gate: Mutex::new(()),
                held_kick: tokio::sync::Notify::new(),
                held_status: watch::channel(Vec::new()).0,
                store_looks: Mutex::new(HashMap::new()),
                push_reached: Mutex::new(HashMap::new()),
                connectivity_grace: Mutex::new(DegradeGrace::default()),
                executing: Mutex::new(HashSet::new()),
                links: OnceLock::new(),
                http: reqwest::Client::builder()
                    .pool_max_idle_per_host(2)
                    .pool_idle_timeout(std::time::Duration::from_secs(10))
                    .connect_timeout(std::time::Duration::from_secs(15))
                    .read_timeout(std::time::Duration::from_secs(30))
                    .timeout(std::time::Duration::from_secs(30))
                    .build()
                    .unwrap_or_else(|_| reqwest::Client::new()),
            }),
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            host.spawn_sync_scheduler();
            host.spawn_remote_wake_delivery();
            host.resume_pending_sidecar_corrections();
        }
        host
    }

    /// Every background task rides the tracker, raced against the shutdown
    /// token: the loops' own exits stay authoritative in normal operation;
    /// the token is the retirement override.
    pub(crate) fn spawn_worker(
        &self,
        fut: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        let cancel = self.inner.shutdown.clone();
        self.inner.tasks.spawn(async move {
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = fut => {}
            }
        });
    }

    fn spawn_worker_on(
        &self,
        runtime: &tokio::runtime::Handle,
        fut: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        let cancel = self.inner.shutdown.clone();
        self.inner.tasks.spawn_on(
            async move {
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = fut => {}
                }
            },
            runtime,
        );
    }

    fn sessions(&self) -> Option<SessionsEngine> {
        lock(&self.inner.sessions).clone()
    }

    fn dispatch_guard(&self) -> Option<DispatchGuard> {
        self.inner.dispatching.fetch_add(1, Ordering::SeqCst);
        let guard = DispatchGuard(self.inner.dispatching.clone());
        (!self.inner.quiesced.load(Ordering::SeqCst)).then_some(guard)
    }

    pub async fn quiesce_for_sleep(&self) -> Result<(), String> {
        let generation = self.inner.quiesce_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.inner.quiesced.store(true, Ordering::SeqCst);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.inner.dispatching.load(Ordering::SeqCst) > 0 {
            if tokio::time::Instant::now() >= deadline {
                self.lift_quiesce();
                return Err("work is still being dispatched".into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let running = self
            .sessions()
            .map_or(0, |sessions| sessions.active_count());
        let background = self
            .sessions()
            .map_or(0, |sessions| sessions.background_count());
        let busy = if running > 0 {
            Some(format!("{running} chat(s) have a turn in flight"))
        } else if background > 0 {
            Some(format!("{background} chat(s) have background work running"))
        } else if self.has_waiting_commands() {
            Some("a message is waiting to run".to_string())
        } else {
            None
        };
        if let Some(why) = busy {
            self.lift_quiesce();
            return Err(why);
        }
        if let Err(why) = self.checkpoint_relayed_chats_for_sleep().await {
            self.lift_quiesce();
            return Err(why);
        }
        let host = self.clone();
        self.spawn_worker(async move {
            tokio::time::sleep(QUIESCE_LEASE).await;
            if host.inner.quiesce_generation.load(Ordering::SeqCst) == generation {
                tracing::warn!(
                    "quiesced for a sleep that never stopped this engine; resuming work"
                );
                host.lift_quiesce();
            }
        });
        Ok(())
    }

    pub fn hold_work(&self) {
        self.inner.quiesced.store(true, Ordering::SeqCst);
    }

    pub fn lift_quiesce(&self) {
        self.inner.boot_recovery_finished.store(true, Ordering::Release);
        if !self.inner.quiesced.swap(false, Ordering::SeqCst) {
            return;
        }
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            let host = self.clone();
            self.spawn_worker(async move {
                host.drain_commands(&handle).await;
                host.drain_queue(&handle).await;
            });
        }
    }

    async fn settle_rolled_back_turn(&self, weak: Weak<ChatDocHandle>) {
        const CATCH_UP_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
        let deadline = tokio::time::Instant::now() + CATCH_UP_WAIT;
        let handle = loop {
            let Some(handle) = weak.upgrade() else {
                return;
            };
            let caught_up = self.inner.config.edge.is_none()
                || lock(&handle.chat2).as_ref().is_some_and(|c| c.caught_up());
            if caught_up {
                break handle;
            }
            drop(handle);
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        };
        let Some(sessions) = self.sessions() else {
            return;
        };
        if !self.is_host(&handle.chat_id)
            || sessions.has_run(&handle.chat_id)
            || sessions.reviving(&handle.chat_id)
        {
            return;
        }
        let Ok(commands) = handle.doc.read_commands() else {
            return;
        };
        let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(true);
        if commands.iter().any(|c| {
            c.status == SessionCommandStatus::Pending || lock(&self.inner.executing).contains(&c.id)
        }) {
            return;
        }
        let stamped = match handle.mark_abandoned_streams(ROLLED_BACK_NOTE) {
            Ok(stamped) => stamped,
            Err(err) => {
                tracing::warn!(chat = %handle.chat_id, error = %err, "settling a lost turn failed");
                return;
            }
        };
        if !stamped.is_empty() {
            tracing::warn!(chat = %handle.chat_id, "a turn was lost with this machine's disk");
            return;
        }
        let Ok(entries) = handle.doc.read_entries_shared() else {
            return;
        };
        let Some(last) = entries.last().filter(|entry| entry.role == MessageRole::User) else {
            return;
        };
        let lost = commands.iter().any(|c| {
            matches!(&c.payload, SessionCommandPayload::Run { message_id, .. } if *message_id == last.id)
                && c.status == SessionCommandStatus::Applied
                && !is_processed(&c.id)
        });
        if lost {
            tracing::warn!(chat = %handle.chat_id, "a turn was lost with this machine's disk");
            if let Err(err) = handle.note_turn_failure(&last.id, ROLLED_BACK_NOTE) {
                tracing::warn!(chat = %handle.chat_id, error = %err, "noting a lost turn failed");
            }
        }
    }

    pub(crate) fn has_waiting_commands(&self) -> bool {
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(false);
        handles.iter().any(|handle| {
            self.is_host(&handle.chat_id)
                && handle.doc.read_commands().is_ok_and(|commands| {
                    commands
                        .iter()
                        .any(|c| c.status == SessionCommandStatus::Pending && !is_processed(&c.id))
                })
        })
    }

    pub fn set_sessions(&self, sessions: SessionsEngine) {
        let statuses = sessions.watch_sessions();
        {
            let mut slot = lock(&self.inner.sessions);
            if slot.is_none() {
                *slot = Some(sessions);
            }
        }
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            let host = self.clone();
            self.spawn_worker(async move {
                host.drain_commands(&handle).await;
                host.drain_queue(&handle).await;
            });
        }
        self.spawn_delegation_watcher(statuses.clone());
        self.spawn_queue_flush_watcher(statuses);
    }

    fn spawn_queue_flush_watcher(&self, mut statuses: watch::Receiver<Vec<zeron_proto::Session>>) {
        let host = self.clone();
        self.spawn_worker(async move {
            while statuses.changed().await.is_ok() {
                let handles: Vec<_> = lock(&host.inner.handles).values().cloned().collect();
                for handle in handles {
                    host.drain_queue(&handle).await;
                }
            }
        });
    }

    pub async fn shutdown_workers(&self) {
        self.inner.shutdown.cancel();
        self.inner.tasks.close();
        self.inner.tasks.wait().await;
        let clients: Vec<_> = lock(&self.inner.handles)
            .values()
            .filter_map(|handle| lock(&handle.chat2).take())
            .collect();
        futures::future::join_all(clients.into_iter().map(|client| client.shutdown())).await;
        let host = self.clone();
        if let Err(error) = tokio::task::spawn_blocking(move || host.flush_all()).await {
            tracing::error!(%error, "shutdown snapshot flush failed");
        }
        let handles = std::mem::take(&mut *lock(&self.inner.handles));
        drop(handles);
        lock(&self.inner.seeding).clear();
        lock(&self.inner.seed_waiting).clear();
        lock(&self.inner.sessions).take();
        if let Ok(queue) = self.merge_queue() {
            queue.disconnect();
        }
    }

    pub fn pause_all_queues(&self) {
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            handle.queue_paused.store(true, Ordering::Release);
        }
    }

    #[doc(hidden)]
    pub fn retirement_probe(&self) -> Box<dyn Fn() -> bool + Send + Sync> {
        let weak = Arc::downgrade(&self.inner);
        Box::new(move || weak.upgrade().is_none())
    }

    pub fn set_repos(&self, repos: crate::repos::Repos) {
        let _ = self.inner.repos.set(repos);
    }

    pub fn set_thread_watches(&self, watches: crate::thread_watches::ThreadWatches) {
        let _ = self.inner.thread_watches.set(watches);
        self.publish_watching();
    }

    pub fn thread_watches(&self) -> Option<&crate::thread_watches::ThreadWatches> {
        self.inner.thread_watches.get()
    }

    pub fn set_project_action_runtime(
        &self,
        project_actions: ProjectActionsStore,
        terminals: Terminals,
    ) {
        let _ = self
            .inner
            .project_action_runtime
            .set((project_actions, terminals));
    }

    pub fn set_uploads(&self, uploads: crate::uploads::Uploads) {
        let _ = self.inner.uploads.set(uploads);
        if tokio::runtime::Handle::try_current().is_ok() {
            self.resume_held_sends();
        }
    }

    pub fn set_links(&self, links: Arc<zeron_rpc::LinkCache>) {
        let _ = self.inner.links.set(links);
    }

    pub fn boot_recovery_finished(&self) {
        self.inner.boot_recovery_finished.store(true, Ordering::Release);
        self.kick_drains();
    }

    fn thaw_recovered_queue(&self, handle: &ChatDocHandle, sessions: &SessionsEngine) {
        if !handle.queue_frozen_by_recovery.load(Ordering::Acquire)
            || !zeron_proto::is_cloud_device(&self.inner.config.device_id, "")
            || !self.inner.boot_recovery_finished.load(Ordering::Acquire)
            || sessions.revival_pending(&handle.chat_id)
        {
            return;
        }
        if handle.queue_frozen_by_recovery.swap(false, Ordering::AcqRel) {
            handle.queue_paused.store(false, Ordering::Release);
        }
    }

    pub fn kick_drains(&self) {
        let handles: Vec<Arc<ChatDocHandle>> =
            lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            let host = self.clone();
            self.spawn_worker(async move {
                host.drain_commands(&handle).await;
                host.drain_queue(&handle).await;
            });
        }
    }

    pub fn set_workspace(&self, workspace: WorkspaceHost) {
        let chats = workspace.watch_chats();
        if self.inner.workspace.set(workspace).is_ok() {
            self.inner.workspace_wired.notify_one();
            self.spawn_cutover_watcher(chats);
            self.spawn_migration_sweep();
            self.kick_sync();
            self.inner.remote_wake_kick.notify_one();
        }
    }

    fn spawn_migration_sweep(&self) {
        const TICK: std::time::Duration = std::time::Duration::from_secs(30);
        const RETRY_GAP_MS: i64 = 10 * 60 * 1000;
        let host = self.clone();
        self.spawn_worker(async move {
            let mut attempted: HashMap<String, i64> = HashMap::new();
            loop {
                tokio::time::sleep(TICK).await;
                let Some(edge) = host.inner.config.edge.clone() else {
                    return;
                };
                let Some(ws) = host.workspace() else { continue };
                let chats: Vec<zeron_proto::Chat> = ws.watch_chats().borrow().clone();
                let device = host.inner.config.device_id.clone();
                let now = now_ms();
                let candidate = chats.into_iter().find(|c| {
                    c.device_id == device
                        && c.room_gen.unwrap_or(1) < 2
                        && !attempted
                            .get(&c.id)
                            .is_some_and(|t| now - *t <= RETRY_GAP_MS)
                });
                let Some(chat) = candidate else { continue };
                attempted.insert(chat.id.clone(), now);
                let cached = lock(&host.inner.handles).get(&chat.id).cloned();
                match cached {
                    Some(handle) => {
                        if handle.room_gen < 2 && !handle.retired.load(Ordering::Relaxed) {
                            tracing::debug!(chat = %chat.id, "migration sweep: arming seed on warm s2 chat");
                            host.spawn_chat2_seed_when_quiet(edge, &chat.id, &handle);
                        }
                    }
                    None => {
                        tracing::debug!(chat = %chat.id, "migration sweep: opening cold s2 chat to seed");
                        if let Err(err) = host.open(&chat.id) {
                            tracing::warn!(chat = %chat.id, error = %err, "migration sweep open failed");
                        }
                    }
                }
            }
        });
    }

    fn spawn_cutover_watcher(&self, mut chats: watch::Receiver<Vec<zeron_proto::Chat>>) {
        let host = self.clone();
        self.spawn_worker(async move {
            loop {
                if chats.changed().await.is_err() {
                    return;
                }
                let flipped: Vec<String> = chats
                    .borrow_and_update()
                    .iter()
                    .filter(|c| c.room_gen.unwrap_or(1) >= 2)
                    .map(|c| c.id.clone())
                    .collect();
                if flipped.is_empty() {
                    continue;
                }
                let mut dropped: Vec<String> = Vec::new();
                let mut stuck_live: Vec<(String, Arc<ChatDocHandle>)> = Vec::new();
                {
                    let mut handles = lock(&host.inner.handles);
                    for chat_id in flipped {
                        let Some(handle) = handles.get(&chat_id) else {
                            continue;
                        };
                        if handle.room_gen >= 2 {
                            continue;
                        }
                        let live_writer = Arc::strong_count(&handle.doc) > 1;
                        if live_writer {
                            stuck_live.push((chat_id, handle.clone()));
                            continue;
                        }
                        handle.retired.store(true, Ordering::Relaxed);
                        handles.remove(&chat_id);
                        tracing::info!(chat = %chat_id,
                            "s2 handle dropped on chat2 cutover; watchers resubscribe onto the new room");
                        dropped.push(chat_id);
                    }
                }
                for (chat_id, handle) in stuck_live {
                    if host.is_host(&chat_id)
                        && let Some(edge) = host.inner.config.edge.clone()
                    {
                        host.spawn_chat2_seed_when_quiet(edge, &chat_id, &handle);
                    }
                }
                for chat_id in dropped {
                    if !host.is_host(&chat_id) {
                        continue;
                    }
                    match host.open(&chat_id) {
                        Ok(_) => tracing::info!(chat = %chat_id,
                            "reopened as chat2 after cutover drop (host, pending work possible)"),
                        Err(err) => tracing::warn!(chat = %chat_id, error = %err,
                            "chat2 reopen after cutover drop failed"),
                    }
                }
            }
        });
    }

    pub fn workspace(&self) -> Option<&WorkspaceHost> {
        self.inner.workspace.get()
    }

    pub fn device_id(&self) -> &str {
        &self.inner.config.device_id
    }

    pub fn default_harness(&self) -> HarnessId {
        self.inner.config.default_harness
    }

    /// Open (or return) the chat's doc handle: load the local snapshot (or init fresh),
    /// start the change-driven task, and request budgeted sync when configured.
    pub fn open(&self, chat_id: &str) -> Result<Arc<ChatDocHandle>, EngineError> {
        let handle = self.open_local(chat_id)?;
        Self::note_reopen(&handle);
        self.activate_sync(&handle);
        Ok(handle)
    }

    /// For a caller that only reads: this engine writes the chats it hosts, so
    /// their copy here is current without a socket.
    pub(crate) fn open_to_read(&self, doc_id: &str) -> Result<Arc<ChatDocHandle>, EngineError> {
        if self.hosted_here(doc_id) {
            self.open_local(doc_id)
        } else {
            self.open(doc_id)
        }
    }

    // No open: a search over every chat must not cache handles or start their sync.
    pub fn transcript_prose(&self, chat_id: &str) -> Option<Vec<zeron_doc::EntryProse>> {
        let live = lock(&self.inner.handles).get(chat_id).cloned();
        match live {
            Some(handle) => Some(self.inner.store.open_chat_prose(chat_id, handle.doc().doc())),
            None => self.inner.store.chat_prose(chat_id),
        }
    }

    /// Another device's chat is not run here: its copy's transcript says
    /// whether the question is still open.
    fn awaits_input(&self, sessions: &SessionsEngine, chat_id: &str, request_id: &str) -> bool {
        if self.is_host(chat_id) {
            return sessions.awaits_input(chat_id, request_id);
        }
        self.open(chat_id)
            .ok()
            .and_then(|handle| handle.doc().read_entries_shared().ok())
            .is_some_and(|entries| {
                entries.iter().flat_map(|e| e.parts.iter()).any(|part| {
                    matches!(
                        part,
                        MessagePart::Input { request_id: id, resolved: false, .. } if id == request_id
                    )
                })
            })
    }

    pub fn today_runs(
        &self,
        chats: &[zeron_proto::Chat],
        since_ms: i64,
        chat_ids: Option<&[String]>,
    ) -> zeron_proto::TodayRuns {
        let runs = crate::today_runs::today_runs(chats, since_ms, chat_ids, |chat| {
            self.chat_runs_since(chat, since_ms).unwrap_or_default()
        });
        self.inner.kept_runs.keep_active_since(chats, since_ms);
        runs
    }

    fn chat_runs_since(
        &self,
        chat: &zeron_proto::Chat,
        since_ms: i64,
    ) -> Option<(Vec<Turn>, Vec<Wait>)> {
        let kept_runs = &self.inner.kept_runs;
        if let Some(runs) = kept_runs.unchanged_since(chat, since_ms) {
            return Some(runs);
        }
        let handle = self.open_local(&chat.id).ok()?;
        let kept = {
            let handles = lock(&self.inner.handles);
            match handles.get(&chat.id) {
                Some(live) if Arc::ptr_eq(live, &handle) => kept_runs.chat(&chat.id, handle.room_gen),
                _ => Arc::default(),
            }
        };
        Some(kept.read_since(handle.doc().doc(), since_ms))
    }

    pub fn peek_thread_summary(&self, chat_id: &str) -> Result<serde_json::Value, EngineError> {
        let store = &self.inner.store;
        let live = lock(&self.inner.handles).get(chat_id).cloned();
        if let Some(handle) = live {
            return handle
                .doc()
                .thread_summary()
                .map_err(|e| EngineError::Other(e.to_string()));
        }
        // What a crash left out of the snapshot.
        let waiting = store.has_waiting_updates(chat_id)?;
        if !waiting && let Some(summary) = store.kept_summary(chat_id) {
            return Ok(summary);
        }
        let saved = store.peek_stored(chat_id)?;
        let mut unsaved = Vec::new();
        if waiting {
            unsaved = store.pending_chat_inbox(chat_id)?.0;
            unsaved.extend(
                store
                    .pending_chat_updates(chat_id)?
                    .into_iter()
                    .map(|(_, bytes)| bytes),
            );
        }
        if saved.is_none() && unsaved.is_empty() {
            return Ok(serde_json::json!({"entryCount": 0, "lastRole": null, "lastText": null}));
        }
        let (doc, stored) = saved.unwrap_or_default();
        for bytes in &unsaved {
            if let Err(error) = doc.import(bytes) {
                tracing::warn!(chat = %chat_id, %error, "summary skips an unsaved update");
            }
        }
        let summary = zeron_doc::SessionDoc::from_doc(doc)
            .thread_summary()
            .map_err(|e| EngineError::Other(e.to_string()))?;
        if !waiting && let Some(stored) = stored {
            store.keep_summary(chat_id, &stored, &summary);
        }
        Ok(summary)
    }

    pub fn transcript_entries(&self, doc_id: &str) -> Option<Vec<zeron_doc::SessionMessageEntry>> {
        let live = lock(&self.inner.handles).get(doc_id).cloned();
        let entries = match live {
            Some(handle) => handle.doc().read_entries_whole().ok()?,
            None => zeron_doc::SessionDoc::from_doc(self.inner.store.peek_doc(doc_id).ok()??)
                .read_entries_whole()
                .ok()?,
        };
        Some(zeron_doc::join_continuation_entries(entries))
    }

    pub fn subagent_doc_ids(&self) -> Vec<String> {
        self.inner
            .store
            .doc_ids_containing("--sub--")
            .unwrap_or_default()
    }

    /// Explicit viewport navigation; automatic watch retries and MCP reads use
    /// `open` instead. The sequence also orders focuses in the same millisecond.
    pub fn focus_chat(&self, chat_id: &str) -> Result<(), EngineError> {
        let handle = self.open_local(chat_id)?;
        let focus = self.inner.focus_clock.fetch_add(1, Ordering::AcqRel) + 1;
        handle.last_focus.fetch_max(focus, Ordering::AcqRel);
        Self::note_reopen(&handle);
        self.activate_sync(&handle);
        Ok(())
    }

    fn note_reopen(handle: &ChatDocHandle) {
        lock(&handle.reopen).opened = now_ms();
    }

    fn serve_reopen(&self, handle: &ChatDocHandle) -> bool {
        let (opened, pending) = {
            let reopen = lock(&handle.reopen);
            (reopen.opened, reopen.pending.is_some())
        };
        if opened == 0 && !pending {
            return false;
        }
        if !pending && self.is_host(&handle.chat_id) {
            lock(&handle.reopen).opened = 0;
            return false;
        }
        let relay = lock(&handle.relay).clone();
        let client = lock(&handle.chat2);
        let mut reopen = lock(&handle.reopen);
        let opened = std::mem::take(&mut reopen.opened);
        let Some(client) = client.as_ref() else {
            reopen.pending = None;
            return false;
        };
        let now = now_ms();
        if opened != 0
            && reopen.pending.is_none()
            && now - reopen.asked_at >= REOPEN_REFRESH_SPACING_MS
        {
            reopen.asked_at = now;
            let catch_up = client.request_catch_up();
            let host = relay
                .as_ref()
                .filter(|_| client.relay_room())
                .map(|state| state.relay.ask_host());
            reopen.pending = Some(PendingRefresh { catch_up, host, since: now });
            tracing::info!(chat = %handle.chat_id, asks_host = host.is_some(),
                "chat2 reopened while connected; asking the room for anything missed");
        }
        let Some(pending) = reopen.pending else {
            return false;
        };
        let caught_up = client.catch_up_completed(pending.catch_up);
        let answered = pending.host.is_none_or(|ticket| {
            relay.as_ref().is_some_and(|state| state.relay.host_answered(ticket))
        });
        let elapsed_ms = now - pending.since;
        if caught_up && answered {
            reopen.pending = None;
            tracing::info!(chat = %handle.chat_id, elapsed_ms, host_asked = pending.host.is_some(),
                "chat2 reopen: caught up");
            return false;
        }
        if elapsed_ms < REOPEN_REFRESH_DEADLINE_MS {
            return true;
        }
        reopen.pending = None;
        if caught_up {
            tracing::info!(chat = %handle.chat_id, elapsed_ms,
                "chat2 reopen: rows caught up; the host hasn't answered yet");
        } else {
            tracing::info!(chat = %handle.chat_id, elapsed_ms,
                "chat2 reopen: catch-up didn't finish; redialing");
            client.redial();
        }
        false
    }

    pub fn open_local(&self, chat_id: &str) -> Result<Arc<ChatDocHandle>, EngineError> {
        if chat_id.is_empty() {
            return Err(EngineError::Other("a chat needs an id".into()));
        }
        let chat_row = self
            .workspace()
            .and_then(|w| w.chat(chat_id).ok().flatten());
        let registry_gen = match chat_row.as_ref() {
            Some(row) => row.room_gen.unwrap_or(1),
            None => 2,
        };
        {
            let mut handles = lock(&self.inner.handles);
            if let Some(handle) = handles.get(chat_id) {
                let stale = registry_gen >= 2 && handle.room_gen < 2;
                if (stale || handle.retired.load(Ordering::Relaxed)) && !self.pinned(handle) {
                    handle.retired.store(true, Ordering::Relaxed);
                    handles.remove(chat_id);
                } else {
                    handle.touch();
                    return Ok(handle.clone());
                }
            }
        }
        let opening = lock(&self.inner.opening);
        if let Some(handle) = lock(&self.inner.handles).get(chat_id) {
            handle.touch();
            return Ok(handle.clone());
        }
        self.inner.document_loads.fetch_add(1, Ordering::Relaxed);
        let stored = self.inner.store.load_doc(chat_id)?;
        let stored_epoch = stored.as_ref().map(|stored| stored.epoch).unwrap_or(0);
        let room_gen = if stored_epoch >= crate::chat2_host::CHAT2_DOC_EPOCH {
            if registry_gen < 2
                && let Some(ws) = self.workspace()
            {
                let _ = ws.set_chat_room_gen(chat_id, 2);
                tracing::info!(chat = %chat_id,
                    "completed interrupted chat2 flip (local epoch 2, registry said s2)");
            }
            2
        } else {
            registry_gen
        };
        let deferred_adoption = room_gen >= 2
            && stored_epoch < crate::chat2_host::CHAT2_DOC_EPOCH
            && self.inner.config.edge.is_none()
            && stored.is_some();
        let mut snapshot_len = 0usize;
        let mut chat2_cursor = 0u64;
        let mut requeue_commands: Vec<SessionCommandEntry> = Vec::new();
        let import_failed = |e| EngineError::Other(format!("snapshot import failed: {e}"));
        let doc = if room_gen >= 2 {
            match stored {
                Some(stored) if stored.epoch >= crate::chat2_host::CHAT2_DOC_EPOCH => {
                    snapshot_len = stored.bytes;
                    chat2_cursor = stored.cursor;
                    SessionDoc::from_doc(stored.doc.map_err(import_failed)?)
                }
                Some(stored) if self.inner.config.edge.is_none() => {
                    tracing::info!(chat = %chat_id, old_epoch = stored.epoch,
                        "chat2 adopt deferred (no edge configured)");
                    snapshot_len = stored.bytes;
                    SessionDoc::from_doc(stored.doc.map_err(import_failed)?)
                }
                Some(stored) => {
                    tracing::info!(chat = %chat_id, old_epoch = stored.epoch,
                        "chat2 adopt: discarding pre-chat2 local doc (rollback copy kept)");
                    let rollback_id = format!("{chat_id}.pre-chat2");
                    if matches!(self.inner.store.load_snapshot(&rollback_id), Ok(None))
                        && let Ok(Some(bytes)) = self.inner.store.load_snapshot(chat_id)
                    {
                        let _ = self.inner.store.save_snapshot(&rollback_id, &bytes);
                    }
                    if let Ok(raw) = stored.doc {
                        let old_doc = SessionDoc::from_doc(raw);
                        if let Ok(commands) = old_doc.read_commands() {
                            requeue_commands = commands
                                .into_iter()
                                .filter(|c| {
                                    c.status == SessionCommandStatus::Pending
                                        && c.issued_by == self.inner.config.device_id
                                })
                                .collect();
                        }
                    }
                    SessionDoc::init(chat_id)?
                }
                None => {
                    let doc = SessionDoc::init(chat_id)?;
                    if let Ok(snapshot) = doc.export_snapshot() {
                        let _ = self.inner.store.save_snapshot_with_cursor(
                            chat_id,
                            &snapshot,
                            0,
                            crate::chat2_host::CHAT2_DOC_EPOCH,
                        );
                    }
                    doc
                }
            }
        } else {
            match stored {
                Some(stored) => {
                    snapshot_len = stored.bytes;
                    SessionDoc::from_doc(stored.doc.map_err(import_failed)?)
                }
                None => SessionDoc::init(chat_id)?,
            }
        };
        let mut parked_retirement: Option<(String, i64)> = None;
        if room_gen >= 2 {
            for (_, bytes) in self.inner.store.pending_chat_updates(chat_id)? {
                doc.import(&bytes)
                    .map_err(|e| EngineError::Other(e.to_string()))?;
            }
            let (received, _) = self.inner.store.pending_chat_inbox(chat_id)?;
            for bytes in received {
                if let Err(err) = doc.import(&bytes) {
                    tracing::warn!(chat = %chat_id, error = %err, "chat relay: couldn't replay a kept update");
                }
            }
            let parked_key = crate::chat2_host::parked_inbox(chat_id);
            let (parked, newest) = self.inner.store.pending_chat_inbox(&parked_key)?;
            if !parked.is_empty() {
                let mut waiting = false;
                for bytes in &parked {
                    match doc.import(bytes) {
                        Ok(status) => waiting |= status.pending.is_some(),
                        Err(err) => tracing::warn!(chat = %chat_id, error = %err, "chat relay: couldn't replay a parked update"),
                    }
                }
                if !waiting {
                    parked_retirement = Some((parked_key, newest));
                }
            }
        }
        let doc = Arc::new(doc);
        let persistence = (room_gen >= 2 && !deferred_adoption).then(|| {
            crate::chat_persistence::ChatPersistence::new(
                &doc,
                self.inner.store.clone(),
                chat_id.to_string(),
                chat2_cursor,
                self.inner.config.edge.is_some(),
            )
        });
        if let Some((parked_key, newest)) = parked_retirement {
            match &persistence {
                Some(persistence) => {
                    persistence.dirty(true);
                    persistence.flush_sync();
                    if persistence.is_clean() {
                        self.inner.store.retire_chat_inbox(&parked_key, newest)?;
                    }
                }
                None => tracing::info!(chat = %chat_id, "parked updates replayed; kept until a chat2 save holds them"),
            }
        }
        let changed_persistence = persistence.clone();
        let kept_runs = self.inner.kept_runs.clone();
        let changed_chat = chat_id.to_string();

        let (changed_tx, changed_rx) = watch::channel(0u64);
        let (messages_tx, _) = watch::channel(TranscriptSnapshot::default());
        let transcript_history = Arc::new(Mutex::new(
            crate::transcript_history::TranscriptHistory::default(),
        ));
        let history = transcript_history.clone();
        let watched = messages_tx.clone();
        let weak_doc = Arc::downgrade(&doc);
        let sub = doc.doc().subscribe_root(Arc::new(move |diff| {
            if watched.receiver_count() > 0 {
                if let Some(doc) = weak_doc.upgrade() {
                    lock(&history).observe(doc.doc(), &diff);
                }
            } else {
                *lock(&history) = Default::default();
            }
            if let Some(persistence) = &changed_persistence {
                persistence.dirty(false);
            }
            kept_runs.observe(&changed_chat, &diff);
            changed_tx.send_modify(|v| *v = v.wrapping_add(1));
        }));
        let initial_queue = doc.read_queue().unwrap_or_default();
        let recovered_queue_pending = !initial_queue.is_empty();
        let recovered_interrupts = initial_queue
            .iter()
            .filter(|row| row.send_now == Some(QueueSendNow::Interrupt))
            .map(|row| (row.id.clone(), None))
            .collect();
        let (queue_tx, _) = watch::channel(initial_queue);

        doc.set_keep_read_cache(false);
        let handle = Arc::new(ChatDocHandle {
            chat_id: chat_id.to_string(),
            device_id: self.inner.config.device_id.clone(),
            doc: doc.clone(),
            sync_kick: self.inner.sync_kick.clone(),
            unwatch_waiter: Arc::new(AtomicBool::new(false)),
            unwatch_cancel: CancellationToken::new(),
            runtime: tokio::runtime::Handle::try_current().ok(),
            messages_tx,
            transcript_import: Mutex::default(),
            transcript_history,
            queue_tx,
            changes: changed_rx.clone(),
            drain_lock: tokio::sync::Mutex::new(()),
            command_drain_lock: tokio::sync::Mutex::new(()),
            steered_rows: Mutex::new(Vec::new()),
            held_sends: Mutex::new(HashMap::new()),
            interrupts: Mutex::new(recovered_interrupts),
            held_handbacks: Mutex::new(HashMap::new()),
            stopped_by: Mutex::new(None),
            queue_paused: AtomicBool::new(recovered_queue_pending),
            queue_frozen_by_recovery: AtomicBool::new(recovered_queue_pending),
            mirror_dirty: AtomicBool::new(true),
            last_access: AtomicI64::new(now_ms()),
            last_focus: AtomicU64::new(0),
            sync_focus_served: AtomicU64::new(0),
            snapshot_bytes: AtomicUsize::new(snapshot_len),
            room_gen,
            retired: AtomicBool::new(false),
            checkpointing: Arc::new(AtomicBool::new(false)),
            chat2: Mutex::new(None),
            sync_started: AtomicBool::new(false),
            sync_requested: AtomicBool::new(false),
            sync_background: AtomicBool::new(false),
            sync_last_started: AtomicI64::new(0),
            sync_wait_since: AtomicI64::new(0),
            sync_displaced: AtomicBool::new(false),
            sync_service_until: AtomicI64::new(0),
            sync_wake_version: AtomicI64::new(0),
            sync_wake_ticket: AtomicU64::new(0),
            wake_durable_mark: AtomicU64::new(0),
            sync_cancel: Mutex::new(CancellationToken::new()),
            writers: Arc::new(AtomicUsize::new(0)),
            persistence,
            chat2_pending_local: Mutex::new(Vec::new()),
            relay_import_publish: Mutex::new(RelayImportPublishState::default()),
            publication_failed: AtomicBool::new(false),
            checkpoint_barrier: AtomicBool::new(
                self.inner.config.edge.is_some()
                    && room_gen >= 2
                    && self
                        .inner
                        .store
                        .has_rejected_chat_updates(chat_id)
                        .unwrap_or(false),
            ),
            checkpoint_barrier_lock: Mutex::new(()),
            barrier_wake: Arc::new(tokio::sync::Notify::new()),
            checkpoint_too_large_vv: Mutex::new(None),
            chat2_local_sub: Mutex::new(None),
            relay: Mutex::new(None),
            reopen: Mutex::new(ReopenRefresh::default()),
            sync_caught_up_logged: AtomicBool::new(false),
            sync_caught_up_at: Mutex::new(None),
            followers: AtomicUsize::new(0),
            followed_since: AtomicI64::new(0),
            _sub: sub,
        });
        self.arm_existing_queue_edit_expiries(&handle);

        if self.inner.config.edge.is_some() {
            if room_gen >= 2 {
                if !self.inner.store.chat_outbox_initialized(chat_id)? {
                    match crate::chat2_host::publication_updates(doc.doc())
                        .map_err(EngineError::Other)?
                    {
                        crate::chat2_host::CappedExport::Chunks(updates) => {
                            self.inner.store.initialize_chat_outbox(chat_id, &updates)?;
                        }
                        crate::chat2_host::CappedExport::NeedsCheckpoint { blob } => {
                            tracing::warn!(
                                chat = %chat_id,
                                bytes = blob.len(),
                                "chat2: initial publication contains indivisible oversized op; scheduling checkpoint recovery"
                            );
                            self.inner
                                .store
                                .initialize_chat_outbox_rejected(chat_id, &blob)?;
                            handle.note_checkpoint_barrier();
                        }
                    }
                }
                let weak_push = Arc::downgrade(&handle);
                let publication_store = self.inner.store.clone();
                let own_order = Mutex::new(crate::chat2_host::OwnOpsOrder::new(doc.doc()));
                let sub = doc
                    .doc()
                    .subscribe_local_update(Box::new(move |bytes: &Vec<u8>| {
                        if let Some(handle) = weak_push.upgrade() {
                            handle.wake_checkpoint_if_parked_for_size();
                            let exported = {
                                let mut order = lock(&own_order);
                                let exported = order.order(handle.doc.doc(), bytes);
                                let mut state = lock(&handle.relay_import_publish);
                                if state.in_flight > 0 {
                                    state.deferred.push(exported);
                                    return true;
                                }
                                exported
                            };
                            handle.publish_local_export(&publication_store, exported);
                        }
                        true
                    }));
                *lock(&handle.chat2_local_sub) = Some(sub);
                for command in &requeue_commands {
                    let _ = doc.queue_command(command);
                }
            }
        }
        self.inner.kept_runs.forget(chat_id);
        lock(&self.inner.handles).insert(chat_id.to_string(), handle.clone());
        drop(opening);
        self.kick_sync();
        self.spawn_worker(chat_task(self.clone(), Arc::downgrade(&handle), changed_rx));
        self.evict_over_budget();
        Ok(handle)
    }

    pub fn enqueue_wakeup(&self, chat_id: &str) -> Result<(), EngineError> {
        self.inner
            .store
            .schedule_sync_job(chat_id, if chat_id == "*" { "reconcile" } else { "wake" })?;
        Ok(())
    }

    pub fn activate_sync(&self, handle: &Arc<ChatDocHandle>) {
        handle.sync_background.store(false, Ordering::Release);
        if !handle.sync_started.load(Ordering::Acquire) {
            let _ = handle.sync_wait_since.compare_exchange(
                0,
                now_ms(),
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        if self.inner.config.edge.is_some() && !self.inner.edge_disconnected.load(Ordering::Acquire)
        {
            handle.sync_requested.store(true, Ordering::Release);
            self.kick_sync();
        }
    }

    pub(crate) fn kick_sync(&self) {
        self.inner.sync_kick.notify_one();
    }

    /// A steer or a wake starts a turn without opening the chat, so nothing has
    /// asked for its socket yet.
    pub(crate) fn sync_for_turn(&self, chat_id: &str) {
        let loaded = lock(&self.inner.handles).get(chat_id).cloned();
        if let Some(handle) = loaded {
            handle.sync_displaced.store(false, Ordering::Release);
            self.activate_sync(&handle);
        }
    }

    /// Another device shows this chat: its socket is kept while the result
    /// lives. None for a chat hosted elsewhere.
    pub(crate) fn follow(&self, chat_id: &str) -> Result<Option<ChatFollower>, EngineError> {
        if !self.hosted_here(chat_id) {
            return Ok(None);
        }
        let handle = self.open_local(chat_id)?;
        handle.followers.fetch_add(1, Ordering::AcqRel);
        handle.followed_since.store(now_ms(), Ordering::Release);
        self.activate_sync(&handle);
        Ok(Some(ChatFollower(handle)))
    }

    /// A lease or a view keeps the document. Only a running turn, or a chat
    /// another device hosts, also needs its socket: whatever an idle chat gets
    /// to send later, and any wake for it, puts it in line by itself.
    fn needs_socket(&self, handle: &ChatDocHandle) -> bool {
        let Some(sessions) = self.sessions() else {
            return handle.sync_protected();
        };
        let running = sessions
            .session_status(&handle.chat_id)
            .is_some_and(|session| {
                matches!(
                    session.status,
                    zeron_proto::SessionStatus::Working | zeron_proto::SessionStatus::AwaitingInput
                )
            });
        // A sub-agent's transcript has no session row: its lease says it runs.
        let sub_runs =
            || handle.chat_id.contains("--sub--") && handle.writers.load(Ordering::Acquire) > 0;
        running || (handle.sync_protected() && (sub_runs() || !self.hosted_here(&handle.chat_id)))
    }

    fn is_own(&self, handle: &ChatDocHandle) -> bool {
        self.sessions().is_some() && self.hosted_here(&handle.chat_id)
    }

    fn has_errand(&self, handle: &ChatDocHandle) -> bool {
        let store = &self.inner.store;
        handle.owes_checkpoint()
            || store
                .has_pending_chat_updates(&handle.chat_id)
                .unwrap_or(true)
            || store
                .sync_job_version(&handle.chat_id, "wake")
                .map_or(true, |wake| wake.is_some())
    }

    fn slot_claim(&self, handle: &ChatDocHandle) -> Claim {
        let own = self.is_own(handle);
        if own && let Some(since) = handle.followed_since() {
            Claim::Followed(since)
        } else if self.needs_socket(handle) {
            Claim::Live
        } else if own && handle.room_gen >= 2 && !self.has_errand(handle) {
            Claim::Spare
        } else {
            Claim::Errand
        }
    }

    fn slot_waiter(&self, handle: &ChatDocHandle, now: i64) -> slots::Waiter {
        let _ =
            handle
                .sync_wait_since
                .compare_exchange(0, now, Ordering::AcqRel, Ordering::Acquire);
        let focus = self.sync_focus(handle);
        slots::Waiter {
            id: handle.chat_id.clone(),
            claim: self.slot_claim(handle),
            focus: if focus > handle.sync_focus_served.load(Ordering::Acquire) {
                focus
            } else {
                0
            },
            displaced: handle.sync_displaced.load(Ordering::Acquire),
            started: handle.sync_last_started.load(Ordering::Acquire),
            since: handle.sync_wait_since.load(Ordering::Acquire),
        }
    }

    /// The window on this computer reads an own chat from its document.
    fn sync_focus(&self, handle: &ChatDocHandle) -> u64 {
        if self.is_own(handle) {
            0
        } else {
            handle.last_focus.load(Ordering::Acquire)
        }
    }

    fn leave_sync_line(&self, handle: &Arc<ChatDocHandle>) {
        handle.sync_requested.store(false, Ordering::Release);
        handle.sync_wait_since.store(0, Ordering::Release);
        // A turn or a follower that came since the pass looked has already asked.
        if self.slot_claim(handle).keeps() {
            self.activate_sync(handle);
        }
    }

    fn prepare_sync_admission(
        &self,
        handle: &ChatDocHandle,
        wake_version: Option<i64>,
    ) -> Result<Option<SyncAdmission>, EngineError> {
        if handle.room_gen >= 2 {
            return Ok(Some(SyncAdmission::Join));
        }
        let row = match self.workspace() {
            Some(workspace) => workspace.chat(&handle.chat_id)?,
            None => None,
        };
        match row {
            None => Ok(Some(SyncAdmission::Seed)),
            Some(row) if row.device_id == self.inner.config.device_id => {
                Ok(Some(SyncAdmission::Seed))
            }
            Some(row) if row.room_gen.unwrap_or(1) < 2 => {
                if let Some(version) = wake_version {
                    self.inner
                        .store
                        .complete_sync_job(&handle.chat_id, "wake", version)?;
                }
                handle.sync_requested.store(false, Ordering::Release);
                Ok(None)
            }
            Some(_) => Ok(None),
        }
    }

    fn prepare_stored_sync_admission(
        &self,
        chat_id: &str,
        wake_version: Option<i64>,
    ) -> Result<Option<SyncAdmission>, EngineError> {
        if self.inner.store.snapshot_epoch(chat_id)? >= crate::chat2_host::CHAT2_DOC_EPOCH {
            return Ok(Some(SyncAdmission::Join));
        }
        let row = match self.workspace() {
            Some(ws) => ws.chat(chat_id)?,
            None => None,
        };
        match row {
            None => Ok(Some(SyncAdmission::Join)),
            Some(row) if row.room_gen.unwrap_or(1) >= 2 => Ok(Some(SyncAdmission::Join)),
            Some(row) if row.device_id == self.inner.config.device_id => {
                Ok(Some(SyncAdmission::Seed))
            }
            Some(_) => {
                if let Some(version) = wake_version {
                    self.inner
                        .store
                        .complete_sync_job(chat_id, "wake", version)?;
                }
                Ok(None)
            }
        }
    }

    /// A chat known only by its stored work stands in line like a loaded one.
    fn line_up_stored(&self, chat_id: &str) -> Option<Arc<ChatDocHandle>> {
        match self.open_local(chat_id) {
            Ok(handle) => {
                handle.sync_background.store(true, Ordering::Release);
                handle.sync_requested.store(true, Ordering::Release);
                Some(handle)
            }
            Err(error) => {
                tracing::warn!(chat = %chat_id, %error, "durable sync work deferred");
                None
            }
        }
    }

    fn spawn_sync_scheduler(&self) {
        let weak = Arc::downgrade(&self.inner);
        let kick = self.inner.sync_kick.clone();
        let mut jobs = self.inner.store.watch_sync_jobs();
        let mut outbox = self.inner.store.watch_outbox();
        let mut socket_contention = zeron_sync::budget::shared().watch_socket_contention();
        self.spawn_worker(async move {
            use futures::{StreamExt, stream::FuturesUnordered};
            let mut registry_chats: Option<watch::Receiver<Vec<zeron_proto::Chat>>> = None;
            let mut registry_synced: Option<watch::Receiver<bool>> = None;
            let mut busy = true;
            let mut resting = false;
            let mut last_pass: Option<tokio::time::Instant> = None;
            let mut disk_cursor = String::new();
            let mut rotation = slots::Rotation::default();
            let mut lined_up = false;
            // Read from disk only once they have a slot: read ahead of it, the limit
            // on idle documents puts them straight back.
            let mut next_up: Vec<String> = Vec::new();
            let mut stopping = FuturesUnordered::<tokio::task::JoinHandle<String>>::new();
            let mut stopping_ids = HashSet::new();
            loop {
                if let Some(last) = last_pass {
                    tokio::select! {
                        _ = tokio::time::sleep_until(last + SYNC_PASS_SPACING), if busy => {}
                        _ = tokio::time::sleep_until(last + SYNC_REST_SPACING), if resting => {}
                        _ = kick.notified() => {}
                        Ok(()) = jobs.changed() => {}
                        Ok(()) = outbox.changed() => {
                            let Some(inner) = weak.upgrade() else { return };
                            let changed = inner.store.take_outbox_changes();
                            let handles = lock(&inner.handles);
                            let own = changed.iter().all(|id| {
                                !stopping_ids.contains(id)
                                    && handles.get(id).is_some_and(|h| {
                                        h.sync_started.load(Ordering::Acquire)
                                            && !h.publication_failed.load(Ordering::Acquire)
                                    })
                            });
                            drop(handles);
                            if own && !busy {
                                continue;
                            }
                        }
                        Ok(()) = socket_contention.changed() => {}
                        Some(Ok(())) = changed(&mut registry_chats) => {}
                        Some(Ok(())) = changed(&mut registry_synced) => {}
                        Some(result) = stopping.next(), if !stopping.is_empty() => {
                            match result {
                                Ok(id) => { stopping_ids.remove(&id); }
                                Err(error) => tracing::error!(%error, "chat sync teardown failed"),
                            }
                            busy = true;
                            continue;
                        }
                    }
                    tokio::time::sleep_until(last + SYNC_PASS_SPACING).await;
                }
                last_pass = Some(tokio::time::Instant::now());
                jobs.borrow_and_update();
                outbox.borrow_and_update();
                if let Some(inner) = weak.upgrade() {
                    inner.store.take_outbox_changes();
                }
                socket_contention.borrow_and_update();
                let Some(inner) = weak.upgrade() else { return };
                let host = Self { inner };
                #[cfg(test)]
                host.inner.scheduler_passes.fetch_add(1, Ordering::Relaxed);
                if let Some(ws) = host.workspace() {
                    if registry_chats.is_none() {
                        registry_chats = Some(ws.watch_chats());
                        registry_synced = Some(ws.watch_registry_synced());
                    }
                }
                for rx in [&mut registry_chats].into_iter().flatten() {
                    rx.borrow_and_update();
                }
                for rx in [&mut registry_synced].into_iter().flatten() {
                    rx.borrow_and_update();
                }
                busy = host.evict_over_budget();
                resting = false;
                if host.inner.edge_disconnected.load(Ordering::Acquire) {
                    continue;
                }
                let Some(edge) = host.inner.config.edge.clone() else {
                    continue;
                };
                if let Some(ws) = host.workspace() {
                    if ws.sync_status().is_some_and(|s| s.synced) {
                        let progress = host.inner.store.reconciliation_progress();
                        busy |= !matches!(progress, Ok(None));
                        if let Ok(Some((version, cursor))) = progress
                        {
                            let mut ids: Vec<_> = ws
                                .watch_chats()
                                .borrow()
                                .iter()
                                .filter(|c| {
                                    c.device_id == host.inner.config.device_id && c.id > cursor
                                })
                                .map(|c| c.id.clone())
                                .collect();
                            ids.sort();
                            ids.truncate(32);
                            let _ = host.inner.store.reconcile_page(version, &ids);
                        }
                    }
                }
                let handles: Vec<_> = lock(&host.inner.handles).values().cloned().collect();
                for handle in &handles {
                    if !handle.publication_failed.load(Ordering::Acquire) {
                        continue;
                    }
                    let client_guard = lock(&handle.chat2);
                    let relay_state = lock(&handle.relay).clone();
                    handle.flush_pending_local_with_client(
                        &host.inner.store,
                        client_guard.as_ref(),
                        relay_state.as_ref(),
                    );
                }

                let durable = match host.inner.store.pending_sync_docs(&disk_cursor, 4) {
                    Ok(page) => page,
                    Err(error) => {
                        tracing::warn!(%error, "durable sync discovery deferred");
                        busy = true;
                        Vec::new()
                    }
                };
                let durable_more = durable.len() == 4;
                busy |= durable_more;
                if durable.is_empty() {
                    disk_cursor.clear();
                }
                let disk_healthy = !handles.iter()
                    .any(|h| h.publication_failed.load(Ordering::Acquire));
                let mut candidates: Vec<_> = handles.iter()
                    .filter(|h| h.sync_requested.load(Ordering::Acquire)
                        && !h.sync_started.load(Ordering::Acquire)
                        && !stopping_ids.contains(&h.chat_id))
                    .map(|h| (h.chat_id.clone(), Some(h.clone()))).collect();
                if disk_healthy {
                    if let Some(last) = durable.last() {
                        disk_cursor = last.clone();
                    }
                    for id in std::mem::take(&mut next_up).into_iter().chain(durable) {
                        if candidates.iter().any(|(chat, _)| chat == &id)
                            || stopping_ids.contains(&id)
                            || handles.iter().any(|h| h.chat_id == id && h.sync_started.load(Ordering::Acquire))
                        {
                            continue;
                        }
                        candidates.push((id, None));
                    }
                }
                if !durable_more {
                    disk_cursor.clear();
                }
                let mut waiting = Vec::new();
                for (id, handle) in candidates {
                    let wake_version = match host.inner.store.sync_job_version(&id, "wake") {
                        Ok(version) => version,
                        Err(error) => {
                            tracing::warn!(chat = %id, %error, "sync admission deferred: wake read failed");
                            busy = true;
                            continue;
                        }
                    };
                    let admission = match &handle {
                        Some(h) => host.prepare_sync_admission(h, wake_version),
                        None => host.prepare_stored_sync_admission(&id, wake_version),
                    };
                    match admission {
                        Ok(Some(_)) => waiting.push((id, handle, wake_version)),
                        Ok(None) => {},
                        Err(error) => {
                            tracing::warn!(chat = %id, %error, "sync admission eligibility deferred");
                            busy = true;
                        }
                    }
                }
                let mut holders = Vec::new();
                for handle in &handles {
                    if !handle.sync_started.load(Ordering::Acquire)
                        || stopping_ids.contains(&handle.chat_id)
                    {
                        continue;
                    }
                    handle.sync_focus_served.fetch_max(handle.last_focus.load(Ordering::Acquire), Ordering::AcqRel);
                    busy |= host.serve_reopen(handle);
                    let mut captured = handle.sync_wake_version.load(Ordering::Acquire);
                    let pending_wake = host
                        .inner
                        .store
                        .sync_job_version(&handle.chat_id, "wake")
                        .ok()
                        .flatten();
                    if let Some(version) = pending_wake.filter(|v| *v != captured) {
                        if let Some(client) = lock(&handle.chat2).as_ref() {
                            let ticket = client.request_catch_up();
                            handle.sync_wake_ticket.store(ticket, Ordering::Release);
                            handle.sync_wake_version.store(version, Ordering::Release);
                            handle.wake_durable_mark.store(0, Ordering::Release);
                            captured = version;
                        }
                    }
                    let wake_read_complete = captured != 0
                        && pending_wake == Some(captured)
                        && lock(&handle.chat2).as_ref().is_some_and(|c|
                            c.catch_up_completed(handle.sync_wake_ticket.load(Ordering::Acquire)));
                    let receipted = wake_read_complete && host.wakeup_is_durable(handle);
                    if receipted {
                        let _ =
                            host.inner
                                .store
                                .complete_sync_job(&handle.chat_id, "wake", captured);
                    }
                    // The save a receipt waits for lands on the persister's
                    // worker, a pass or more later. Closing before it does
                    // leaves the wake on disk to be admitted all over again.
                    let owes_receipt = wake_read_complete && !receipted;
                    let caught_up = lock(&handle.chat2).as_ref().is_some_and(|c| c.caught_up());
                    if caught_up && !handle.sync_caught_up_logged.swap(true, Ordering::AcqRel) {
                        tracing::info!(chat = %handle.chat_id,
                            elapsed_ms = now_ms() - handle.sync_last_started.load(Ordering::Acquire),
                            "chat2 client caught up");
                    }
                    handle.note_caught_up(caught_up);
                    let claim = host.slot_claim(handle);
                    let settled = caught_up
                        && !owes_receipt
                        && !claim.keeps()
                        && (claim == Claim::Spare || !host.has_errand(handle));
                    if settled
                        && handle.relay_lets_socket_close()
                        && (now_ms() - handle.last_access.load(Ordering::Relaxed) >= SYNC_IDLE_MS
                            || handle.sync_background.load(Ordering::Acquire))
                    {
                        host.leave_sync_line(handle);
                        stopping_ids.insert(handle.chat_id.clone());
                        stopping.push(host.inner.tasks.spawn(host.stop_sync_owned(handle.clone())));
                        continue;
                    }
                    if claim.keeps() {
                        busy |= !caught_up || pending_wake.is_some();
                        // What a follower sent wears off by itself.
                        resting |= matches!(claim, Claim::Followed(_))
                            && handle.followers.load(Ordering::Acquire) == 0;
                    } else {
                        busy |= !settled;
                        resting = true;
                    }
                    holders.push(slots::Holder {
                        id: handle.chat_id.clone(),
                        claim,
                        caught_up,
                        settled: settled && handle.reader_had_time(),
                        writer: handle.writers.load(Ordering::Acquire) > 0,
                        focus: host.sync_focus(handle),
                        started: handle.sync_last_started.load(Ordering::Acquire),
                        service_until: handle.sync_service_until.load(Ordering::Acquire),
                    });
                }
                let now = now_ms();
                let waiters: Vec<_> = waiting
                    .iter()
                    .map(|(id, cached, _)| {
                        let loaded = cached
                            .as_ref()
                            .or_else(|| handles.iter().find(|h| &h.chat_id == id));
                        loaded.map_or_else(
                            || slots::Waiter {
                                id: id.clone(),
                                claim: Claim::Errand,
                                focus: 0,
                                displaced: false,
                                started: 0,
                                since: now,
                            },
                            |h| host.slot_waiter(h, now),
                        )
                    })
                    .collect();
                // Stored work shows up a page at a time, so only a whole sweep
                // without a waiter says that nobody waits.
                lined_up |= waiters.iter().any(|w| w.claim != Claim::Spare);
                if !durable_more {
                    busy |= std::mem::take(&mut lined_up);
                }
                let budget = zeron_sync::budget::shared().stats();
                let saturated = budget.sockets >= budget.socket_limit && budget.socket_waiting > 0;
                busy |= saturated;
                let mut stop = Vec::new();
                let mut plan = slots::Plan::default();
                if disk_healthy {
                    if saturated && !budget.resource_paused && stopping_ids.is_empty() {
                        stop.extend(slots::yields(now, &mut holders));
                    }
                    plan = rotation.plan(
                        now,
                        zeron_sync::budget::chat_slots(),
                        stopping_ids.len() + stop.len(),
                        SYNC_ADMISSION_BATCH,
                        holders,
                        waiters,
                    );
                }
                for victim in stop.into_iter().chain(plan.stop) {
                    let Some(handle) = handles.iter().find(|h| h.chat_id == victim.id) else {
                        continue;
                    };
                    if victim.settled {
                        host.leave_sync_line(handle);
                    } else {
                        handle.sync_requested.store(true, Ordering::Release);
                        handle.sync_wait_since.store(now, Ordering::Release);
                        handle.sync_displaced.store(victim.claim.keeps(), Ordering::Release);
                    }
                    stopping_ids.insert(victim.id);
                    stopping.push(host.inner.tasks.spawn(host.stop_sync_owned(handle.clone())));
                }
                next_up = plan.next;
                next_up.retain(|id| waiting.iter().any(|(chat, cached, _)| chat == id && cached.is_none()));
                busy |= !next_up.is_empty();
                let mut admitted = 0;
                for (id, whole_turn) in plan.line {
                    if admitted == plan.admit {
                        break;
                    }
                    let Some(ix) = waiting.iter().position(|(chat, _, _)| *chat == id) else {
                        continue;
                    };
                    let (_, cached, wake_version) = waiting.swap_remove(ix);
                    let Some(handle) = cached.or_else(|| host.line_up_stored(&id)) else {
                        busy = true;
                        continue;
                    };
                    let action = match host.prepare_sync_admission(&handle, wake_version) {
                        Ok(Some(action)) => action,
                        Ok(None) => continue,
                        Err(error) => {
                            tracing::warn!(chat = %id, %error, "sync admission recheck failed");
                            busy = true;
                            continue;
                        }
                    };
                    if handle.sync_started.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    admitted += 1;
                    handle.sync_wait_since.store(0, Ordering::Release);
                    handle.sync_displaced.store(false, Ordering::Release);
                    handle.sync_service_until.store(if whole_turn { now_ms() + SYNC_QUANTUM_MS } else { 0 }, Ordering::Release);
                    handle.sync_focus_served.fetch_max(handle.last_focus.load(Ordering::Acquire), Ordering::AcqRel);
                    handle.sync_last_started.store(now_ms(), Ordering::Release);
                    handle.sync_wake_version.store(wake_version.unwrap_or(0), Ordering::Release);
                    handle.wake_durable_mark.store(0, Ordering::Release);
                    handle.sync_wake_ticket.store(0, Ordering::Release);
                    handle.sync_caught_up_logged.store(false, Ordering::Release);
                    handle.note_caught_up(false);
                    *lock(&handle.reopen) = ReopenRefresh { asked_at: now_ms(), ..Default::default() };
                    match action {
                        SyncAdmission::Join => {
                            let cursor = handle.persistence.as_ref().map_or(0, |p| p.cursor());
                            host.spawn_chat2_join(edge.clone(), &handle, cursor);
                        }
                        SyncAdmission::Seed => {
                            host.spawn_chat2_seed_when_quiet(edge.clone(), &handle.chat_id, &handle);
                        }
                    }
                }
                busy |= admitted > 0
                    || !stopping.is_empty()
                    || handles.iter().any(|h| h.publication_failed.load(Ordering::Acquire));
                drop(waiting);
                busy |= host.evict_over_budget();
            }
        });
    }

    fn stop_sync_owned(
        &self,
        handle: Arc<ChatDocHandle>,
    ) -> impl std::future::Future<Output = String> + Send + 'static {
        let host = self.clone();
        async move {
            host.stop_sync(&handle).await;
            handle.chat_id.clone()
        }
    }

    async fn stop_sync(&self, handle: &ChatDocHandle) {
        lock(&handle.sync_cancel).cancel();
        let client = lock(&handle.chat2).take();
        if let Some(client) = client {
            client.shutdown().await;
        }
        handle.sync_started.store(false, Ordering::Release);
    }

    fn wakeup_is_durable(&self, handle: &ChatDocHandle) -> bool {
        #[cfg(test)]
        self.inner.wake_checks.fetch_add(1, Ordering::Relaxed);
        if handle.publication_failed.load(Ordering::Acquire) {
            return false;
        }
        if self.is_host(&handle.chat_id) {
            let Ok(commands) = handle.doc.read_commands() else {
                return false;
            };
            if commands.iter().any(|c| {
                c.status == SessionCommandStatus::Pending
                    && !self.inner.store.is_processed(&c.id).unwrap_or(false)
            }) {
                return false;
            }
        }
        let Some(persistence) = handle.persistence.as_ref() else {
            self.save_snapshot(handle);
            return false;
        };
        let mut mark = handle.wake_durable_mark.load(Ordering::Acquire);
        if mark == 0 {
            mark = persistence.generation() + 1;
            handle.wake_durable_mark.store(mark, Ordering::Release);
            persistence.request_flush();
        }
        persistence.saved_generation() + 1 >= mark
    }

    fn spawn_sync_worker(
        &self,
        cancel: CancellationToken,
        fut: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        self.spawn_worker(async move {
            tokio::select! { _ = cancel.cancelled() => {}, _ = fut => {} }
        });
    }

    fn spawn_chat2_join(&self, edge: EdgeConfig, handle: &Arc<ChatDocHandle>, cursor: u64) {
        let cancel = CancellationToken::new();
        *lock(&handle.sync_cancel) = cancel.clone();
        let priority = if handle.sync_background.load(Ordering::Acquire) {
            zeron_sync::budget::Priority::Background
        } else {
            zeron_sync::budget::Priority::Interactive
        };
        let chat = handle.chat_id.clone();
        let doc = handle.doc.clone();
        let store = self.inner.store.clone();
        let http = self.inner.http.clone();
        let device = self.inner.config.device_id.clone();
        let weak = Arc::downgrade(handle);
        let host = self.clone();
        let mut token_changes = edge.token_changes();
        self.spawn_sync_worker(cancel.clone(), async move {
            let sink = Arc::new(crate::chat2_host::EngineChatSink::for_handle(
                &doc,
                store,
                chat.clone(),
                weak.clone(),
            ));
            drop(doc);
            let fetcher = Arc::new(crate::chat2_host::EdgeCheckpointFetcher::new(
                http,
                edge.clone(),
                chat.clone(),
            ).with_priority(priority));
            let remote_host = host.remote_host_for(&chat);
            let url = edge.room_url_with_host(format!("/chat2/{chat}/ws"), remote_host.clone());
            let relay_state = relay::relay_layer_enabled()
                .then(|| host.relay_state_for(&weak, &device, sink.clone()))
                .flatten();
            let relay = relay_state.as_ref().map(|state| state.relay.clone());
            let mut wake = zeron_sync::wake::subscribe();
            let mut online = zeron_sync::wake::subscribe_online();
            let mut backoff = crate::workspace_host::JOIN_RETRY_BASE;
            loop {
                if weak.upgrade().is_none() {
                    return;
                }
                let transport = Arc::new(crate::chat2_host::EdgeChatTransport::new(
                    host.inner.http.clone(),
                    edge.clone(),
                    chat.clone(),
                    device.clone(),
                ).with_host_device(remote_host.clone()).with_priority(priority).with_relay(relay.is_some()));
                let dial = tokio::time::timeout(
                    std::time::Duration::from_secs(60),
                    zeron_sync::ChatClient::connect_via_relay(
                        url.clone(),
                        sink.clone(),
                        fetcher.clone(),
                        &device,
                        cursor,
                        transport,
                        relay.clone(),
                    ),
                )
                .await;
                match dial {
                    Ok(Ok(client)) => {
                        if matches!(edge.bearer().await, Err(zeron_rpc::TokenError::SignedOut)) {
                            return;
                        }
                        let Some(handle) = weak.upgrade() else {
                            return;
                        };
                        let mut events = client.events();
                        let mut lifecycle_events = client.events();
                        {
                            let mut client_slot = lock(&handle.chat2);
                            if host.inner.edge_disconnected.load(Ordering::Acquire) || cancel.is_cancelled() { return; }
                            *client_slot = Some(client);
                            let client_ref = client_slot.as_ref().unwrap();
                            let promoted_oversized = handle.release_checkpoint_barrier_with_client(
                                &host.inner.store,
                                Some(client_ref),
                                relay_state.as_ref(),
                            );
                            handle.flush_pending_local_with_client(
                                &host.inner.store,
                                Some(client_ref),
                                relay_state.as_ref(),
                            );
                            if !promoted_oversized && handle.has_checkpoint_barrier() {
                                if let Some(state) = &relay_state {
                                    state.publish_oversized_local(&[]);
                                }
                                if !handle.checkpoint_parked_for_size() {
                                    client_ref.notify_checkpoint_needed();
                                }
                            }
                        }
                        tracing::info!(chat = %chat, "chat2 client admitted (catch-up pending)");
                        match relay_state.clone() {
                            Some(state) => host.spawn_relay_maintenance(&handle, state, cancel.clone()),
                            None => host.spawn_rollback_heal(&handle, cancel.clone()),
                        }
                        let checkpoint_host = host.clone();
                        let checkpoint_weak = weak.clone();
                        host.spawn_sync_worker(cancel.clone(), async move {
                            loop {
                                let wake = {
                                    let Some(handle) = checkpoint_weak.upgrade() else { return };
                                    if checkpoint_host.inner.edge_disconnected.load(Ordering::Acquire) {
                                        return;
                                    }
                                    if handle.has_checkpoint_barrier()
                                        && !handle.checkpoint_parked_for_size()
                                    {
                                        None
                                    } else {
                                        Some(handle.barrier_wake.clone())
                                    }
                                };
                                if let Some(wake) = wake {
                                    let notified = wake.notified();
                                    tokio::pin!(notified);
                                    notified.as_mut().enable();
                                    let still_parked = checkpoint_weak
                                        .upgrade()
                                        .is_none_or(|h| {
                                            !h.has_checkpoint_barrier()
                                                || h.checkpoint_parked_for_size()
                                        });
                                    if still_parked {
                                        notified.await;
                                        continue;
                                    }
                                }
                                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                                let Some(handle) = checkpoint_weak.upgrade() else { return };
                                if checkpoint_host.inner.edge_disconnected.load(Ordering::Acquire) { return; }
                                if !handle.has_checkpoint_barrier()
                                    || handle.checkpoint_parked_for_size()
                                {
                                    continue;
                                }
                                let known = lock(&handle.chat2).as_ref().is_some_and(|c| c.stats().server_known);
                                if !known {
                                    continue;
                                }
                                if !checkpoint_host
                                    .inner
                                    .store
                                    .has_rejected_chat_updates(&handle.chat_id)
                                    .unwrap_or(false)
                                {
                                    handle.release_checkpoint_barrier(&checkpoint_host.inner.store);
                                    continue;
                                }
                                if checkpoint_host.can_post_checkpoint(&handle, "durable-rejection") {
                                    checkpoint_host.spawn_chat2_checkpoint(&handle, "durable-rejection");
                                } else {
                                    checkpoint_host.poll_host_checkpoint_for_rejection(&handle).await;
                                }
                            }
                        });

                        if host.is_host(&chat) {
                            let host = host.clone();
                            let weak = weak.clone();
                            host.clone().spawn_sync_worker(cancel.clone(), async move {
                                for _ in 0..40u32 {
                                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                    let Some(handle) = weak.upgrade() else { return };
                                    let known = lock(&handle.chat2)
                                        .as_ref()
                                        .is_some_and(|c| c.stats().server_known);
                                    if known {
                                        break;
                                    }
                                }
                                let Some(handle) = weak.upgrade() else { return };
                                let no_checkpoint = lock(&handle.chat2)
                                    .as_ref()
                                    .is_some_and(|c| c.stats().server_known && c.stats().checkpoint_size == 0);
                                let has_content = handle
                                    .doc
                                    .read_entries()
                                    .map(|e| !e.is_empty())
                                    .unwrap_or(false);
                                let relayed = lock(&handle.relay).is_some()
                                    && host.workspace().and_then(|ws| ws.chat(&handle.chat_id).ok().flatten())
                                        .is_some_and(|chat| chat.room_gen.unwrap_or(1) >= zeron_proto::relay_gen::RELAY_ROOM_GEN);
                                if no_checkpoint && has_content && !relayed {
                                    tracing::info!(chat = %handle.chat_id,
                                        "chat2 room has rows but no checkpoint; posting bootstrap checkpoint");
                                    host.spawn_chat2_checkpoint(&handle, "bootstrap");
                                }
                            });
                        }
                        {
                            let host = host.clone();
                            let weak = weak.clone();
                            let chat = chat.clone();
                            let is_host = host.is_host(&chat);
                            host.clone().spawn_sync_worker(cancel.clone(), async move {
                                use zeron_sync::chat_client::ChatEvent;
                                loop {
                                    match events.recv().await {
                                        Ok(ChatEvent::ServerReset) if is_host => {
                                            let Some(handle) = weak.upgrade() else { return };
                                            tracing::warn!(chat = %chat, "chat2 room reset; posting seed checkpoint");
                                            host.spawn_chat2_checkpoint(&handle, "server-reset");
                                        }
                                        Ok(ChatEvent::PushRejected) => {
                                            let Some(handle) = weak.upgrade() else { return };
                                            if host.can_post_checkpoint(&handle, "push-rejected") {
                                                tracing::warn!(chat = %chat, "chat2 push rejected; compensating via checkpoint");
                                                host.spawn_chat2_checkpoint(&handle, "push-rejected");
                                            }
                                        }
                                        Ok(_) => {}
                                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                    }
                                }
                            });
                        }
                        drop(handle);
                        if token_changes.is_none() {
                            return;
                        }
                        loop {
                            tokio::select! {
                                event = lifecycle_events.recv() => match event {
                                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                                },
                                _ = crate::workspace_host::token_changed(&mut token_changes) => {
                                    if matches!(edge.bearer().await, Err(zeron_rpc::TokenError::SignedOut)) {
                                        if let Some(handle) = weak.upgrade() {
                                            lock(&handle.chat2).take();
                                        }
                                        tracing::info!(chat = %chat,
                                            "chat2 credentials removed; leaving room");
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(chat = %chat, error = %err,
                            backoff_ms = backoff.as_millis() as u64,
                            "chat2 join failed; retrying");
                    }
                    Err(_) => {
                        tracing::warn!(chat = %chat,
                            backoff_ms = backoff.as_millis() as u64,
                            "chat2 join timed out; retrying");
                    }
                }
                while online.try_recv().is_ok() {}
                tokio::select! {
                    _ = tokio::time::sleep(backoff + crate::workspace_host::join_retry_jitter()) => {
                        backoff = (backoff * 2).min(crate::workspace_host::JOIN_RETRY_CAP);
                    }
                    _ = wake.recv() => {
                        backoff = crate::workspace_host::JOIN_RETRY_BASE;
                    }
                    _ = online.recv() => {
                        backoff = crate::workspace_host::JOIN_RETRY_BASE;
                    }
                    _ = crate::workspace_host::token_changed(&mut token_changes) => {
                        backoff = crate::workspace_host::JOIN_RETRY_BASE;
                    }
                }
            }
        });
    }

    fn spawn_chat2_seed_when_quiet(
        &self,
        edge: EdgeConfig,
        chat_id: &str,
        handle: &Arc<ChatDocHandle>,
    ) {
        const TICK: std::time::Duration = std::time::Duration::from_millis(500);
        const QUIET_TICKS: u32 = 4;
        if !lock(&self.inner.seed_waiting).insert(chat_id.to_string()) {
            return;
        }
        let host = self.clone();
        let chat = chat_id.to_string();
        let weak = Arc::downgrade(handle);
        self.spawn_worker(async move {
            async {
                let mut quiet = 0u32;
                let mut last_vv: Option<Vec<u8>> = None;
                loop {
                    tokio::time::sleep(TICK).await;
                    let Some(handle) = weak.upgrade() else { return };
                    if handle.retired.load(Ordering::Relaxed) {
                        return;
                    }
                    let vv = handle.doc.doc().oplog_vv().encode();
                    if last_vv.as_ref() == Some(&vv) {
                        quiet += 1;
                        if quiet >= QUIET_TICKS {
                            let doc = handle.doc.clone();
                            drop(handle);
                            host.spawn_chat2_seed(edge, &chat, doc);
                            return;
                        }
                    } else {
                        quiet = 0;
                        last_vv = Some(vv);
                    }
                }
            }
            .await;
            lock(&host.inner.seed_waiting).remove(&chat);
        });
    }

    fn spawn_chat2_seed(&self, edge: EdgeConfig, chat_id: &str, doc: Arc<SessionDoc>) {
        {
            let mut seeding = lock(&self.inner.seeding);
            if !seeding.insert(chat_id.to_string()) {
                return;
            }
        }
        let host = self.clone();
        let chat = chat_id.to_string();
        self.spawn_worker(async move {
            let outcome = host.seed_chat2(&edge, &chat, doc).await;
            lock(&host.inner.seeding).remove(&chat);
            match outcome {
                Ok(()) => {
                    tracing::info!(chat = %chat, "chat2 seeded; registry flipped to roomGen 2");
                }
                Err(err) => {
                    tracing::warn!(chat = %chat, error = %err,
                        "chat2 seed failed; chat stays on s2 (retries next open)");
                }
            }
        });
    }

    async fn seed_chat2(
        &self,
        edge: &EdgeConfig,
        chat_id: &str,
        doc: Arc<SessionDoc>,
    ) -> Result<(), String> {
        use base64::Engine as _;
        let vv_at_rebuild = doc.doc().oplog_vv().encode();
        let rebuilt = zeron_doc::rebuild::rebuild_thin_doc(&doc).map_err(|e| e.to_string())?;
        drop(doc);
        if !rebuilt.sidecar.is_empty() {
            tracing::info!(chat = %chat_id, payloads = rebuilt.sidecar.len(),
                "chat2 seed: sidecar parked; outputs stay local");
        }
        let snapshot = rebuilt.doc.export_snapshot().map_err(|e| e.to_string())?;
        let frontier = rebuilt.doc.doc().oplog_vv().encode();
        let bearer = edge.bearer().await.map_err(|e| e.to_string())?;
        let url = format!(
            "{}/chat2/{}/checkpoint?seqCovered=0",
            edge.url.trim_end_matches('/'),
            chat_id
        );
        let _permit = zeron_sync::budget::shared()
            .http(zeron_sync::budget::Priority::Background)
            .await
            .map_err(|e| e.to_string())?;
        let res = self
            .inner
            .http
            .post(&url)
            .bearer_auth(&bearer)
            .header(
                "x-chat2-frontier",
                base64::engine::general_purpose::STANDARD.encode(&frontier),
            )
            .body(snapshot.clone())
            .send()
            .await
            .map_err(|e| format!("seed checkpoint POST: {}", describe_http_error(e)))?;
        if !res.status().is_success() {
            return Err(format!("seed checkpoint HTTP {}", res.status()));
        }
        {
            let handles = lock(&self.inner.handles);
            if let Some(handle) = handles.get(chat_id) {
                if self.seed_blocked(handle) {
                    return Err("chat became active mid-seed; aborted before flip".into());
                }
                if handle.doc.doc().oplog_vv().encode() != vv_at_rebuild {
                    return Err("doc advanced mid-seed; aborted before flip".into());
                }
            }
        }
        let rollback_id = format!("{chat_id}.pre-chat2");
        if matches!(self.inner.store.load_snapshot(&rollback_id), Ok(None))
            && let Ok(Some(old)) = self.inner.store.load_snapshot(chat_id)
        {
            let _ = self.inner.store.save_snapshot(&rollback_id, &old);
        }
        self.inner
            .store
            .save_snapshot_with_cursor(chat_id, &snapshot, 0, crate::chat2_host::CHAT2_DOC_EPOCH)
            .map_err(|e| e.to_string())?;
        let flipped = self
            .workspace()
            .ok_or("no workspace host")?
            .set_chat_room_gen(chat_id, 2)
            .map_err(|e| e.to_string())?;
        if !flipped {
            return Err("chat row vanished during seed".into());
        }
        let dropped = {
            let mut handles = lock(&self.inner.handles);
            if let Some(handle) = handles.get(chat_id) {
                handle.retired.store(true, Ordering::Relaxed);
                if Arc::strong_count(&handle.doc) == 1 {
                    handles.remove(chat_id);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        tracing::info!(chat = %chat_id, handle_dropped = dropped, "chat2 seed complete");
        Ok(())
    }

    pub fn spawn_transcript_salvage(&self, journals_dir: std::path::PathBuf) {
        let host = self.clone();
        self.spawn_worker(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let Some(ws) = host.workspace() else { return };
            let old_form = host.docs_in_the_old_form();
            let chats: Vec<zeron_proto::Chat> = ws.watch_chats().borrow().clone();
            for chat in chats {
                if chat.device_id != host.inner.config.device_id || !old_form.contains(&chat.id) {
                    continue;
                }
                if chat.room_gen.unwrap_or(1) < 2 {
                    continue;
                }
                let journal = journals_dir.join(format!("{}.jsonl", chat.id));
                let journaled = std::fs::metadata(&journal)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false);
                if !journaled {
                    continue;
                }
                if let Err(err) = host.salvage_chat_transcript(&chat.id).await {
                    let _ = host.inner.store.schedule_sync_job(&chat.id, "recovery");
                    tracing::warn!(chat = %chat.id, error = %err, "transcript salvage failed");
                }
            }
            let mut after = String::new();
            let mut jobs_changed = host.inner.store.watch_sync_jobs();
            loop {
                if after.is_empty() {
                    jobs_changed.borrow_and_update();
                    let owed = host
                        .inner
                        .store
                        .pending_sync_jobs("recovery", "", 1)
                        .map_or(true, |jobs| !jobs.is_empty());
                    if !owed {
                        if jobs_changed.changed().await.is_err() {
                            return;
                        }
                        continue;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                let jobs = host
                    .inner
                    .store
                    .pending_sync_jobs("recovery", &after, 1)
                    .unwrap_or_default();
                let Some(chat) = jobs.into_iter().next() else {
                    after.clear();
                    continue;
                };
                after = chat.clone();
                let version = host
                    .inner
                    .store
                    .sync_job_version(&chat, "recovery")
                    .ok()
                    .flatten();
                if host.salvage_chat_transcript(&chat).await.is_ok() {
                    if let Some(version) = version {
                        let _ = host
                            .inner
                            .store
                            .complete_sync_job(&chat, "recovery", version);
                    }
                }
            }
        });
    }

    /// The only chats a salvage can change: those stored before chat2 or with a rollback copy from then.
    fn docs_in_the_old_form(&self) -> HashSet<String> {
        let store = &self.inner.store;
        let found = store
            .doc_ids_below_epoch(crate::chat2_host::CHAT2_DOC_EPOCH)
            .and_then(|below| Ok((below, store.doc_ids_containing(".pre-chat2")?)));
        match found {
            Ok((below, copies)) => copies
                .iter()
                .filter_map(|id| id.strip_suffix(".pre-chat2").map(str::to_owned))
                .chain(below)
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "transcript salvage left for the next start");
                HashSet::new()
            }
        }
    }

    async fn salvage_chat_transcript(&self, chat_id: &str) -> Result<(), String> {
        let stored = self
            .inner
            .store
            .load_snapshot_with_cursor(chat_id)
            .map_err(|e| e.to_string())?;
        if let Some((bytes, _, epoch)) = &stored {
            if *epoch >= crate::chat2_host::CHAT2_DOC_EPOCH || self.inner.config.edge.is_none() {
                let raw = loro::LoroDoc::new();
                raw.import(bytes).map_err(|e| e.to_string())?;
                for (_, update) in self
                    .inner
                    .store
                    .pending_chat_updates(chat_id)
                    .map_err(|e| e.to_string())?
                {
                    raw.import(&update).map_err(|e| e.to_string())?;
                }
                if !SessionDoc::from_doc(raw)
                    .read_entries()
                    .map_err(|e| e.to_string())?
                    .is_empty()
                {
                    return Ok(());
                }
            }
        }
        let rollback_id = format!("{chat_id}.pre-chat2");
        let source = self
            .inner
            .store
            .load_snapshot(&rollback_id)
            .map_err(|e| e.to_string())?
            .or_else(|| {
                stored
                    .filter(|(_, _, epoch)| *epoch < crate::chat2_host::CHAT2_DOC_EPOCH)
                    .map(|(bytes, _, _)| bytes)
            });
        let Some(bytes) = source else { return Ok(()) };
        let raw = loro::LoroDoc::new();
        raw.import(&bytes).map_err(|e| e.to_string())?;
        let fat = SessionDoc::from_doc(raw);
        let rebuilt = zeron_doc::rebuild::rebuild_thin_doc(&fat).map_err(|e| e.to_string())?;
        let entries = rebuilt.doc.read_entries().map_err(|e| e.to_string())?;
        if entries.is_empty() {
            return Ok(());
        }
        let handle = self.open(chat_id).map_err(|e| e.to_string())?;
        if self.inner.config.edge.is_some() {
            tokio::time::timeout(std::time::Duration::from_secs(90), async {
                loop {
                    if lock(&handle.chat2).as_ref().is_some_and(|c| c.caught_up()) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            })
            .await
            .map_err(|_| "recovery deferred: remote history has not converged".to_string())?;
        }
        if !handle
            .doc()
            .read_entries()
            .map_err(|e| e.to_string())?
            .is_empty()
        {
            return Ok(());
        }
        if matches!(self.inner.store.load_snapshot(&rollback_id), Ok(None)) {
            let _ = self.inner.store.save_snapshot(&rollback_id, &bytes);
        }
        let _drain = handle.drain_lock.lock().await;
        let _import = lock(&handle.transcript_import);
        if Arc::strong_count(&handle.doc) > 1
            || !handle
                .doc()
                .read_entries()
                .map_err(|e| e.to_string())?
                .is_empty()
        {
            return Err("doc gained entries mid-salvage; aborted".into());
        }
        for entry in &entries {
            handle
                .doc()
                .push_message(entry)
                .map_err(|e| e.to_string())?;
        }
        tracing::info!(chat = %chat_id, entries = entries.len(),
            "transcript salvaged into chat2 lineage");
        Ok(())
    }

    async fn chat2_maintenance(&self, handle: &Arc<ChatDocHandle>) {
        if handle.retired.load(Ordering::Relaxed) {
            return;
        }
        if lock(&handle.relay).as_ref().is_some_and(|state| state.relaying()) {
            return;
        }
        let stats = match &*lock(&handle.chat2) {
            Some(client) => client.stats(),
            None => return,
        };
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        let chat_id = handle.chat_id.clone();
        let doc = handle.doc.clone();
        let body = tokio::task::spawn_blocking(move || {
            let tail =
                zeron_doc::materialize_tail(&doc, now_ms(), zeron_doc::TAIL_MESSAGE_COUNT).ok()?;
            serde_json::to_vec(&tail).ok()
        })
        .await
        .ok()
        .flatten();
        if let Some(body) = body {
            let http = self.inner.http.clone();
            let edge_tail = edge.clone();
            let chat = chat_id.clone();
            self.spawn_worker(async move {
                let Ok(bearer) = edge_tail.bearer().await else {
                    return;
                };
                let url = format!(
                    "{}/chat2/{}/tail",
                    edge_tail.url.trim_end_matches('/'),
                    chat
                );
                let Ok(_permit) = zeron_sync::budget::shared()
                    .http(zeron_sync::budget::Priority::Background)
                    .await
                else {
                    return;
                };
                let _ = http
                    .put(&url)
                    .bearer_auth(&bearer)
                    .header("content-type", "application/json")
                    .body(body)
                    .send()
                    .await;
            });
        }
        let snapshot = handle
            .snapshot_bytes
            .load(Ordering::Relaxed)
            .max(handle.persistence.as_ref().map_or(0, |p| p.snapshot_bytes()));
        if !threshold_checkpoint_due(stats.row_bytes, stats.row_count, snapshot as u64) {
            return;
        }
        self.spawn_chat2_checkpoint(handle, "threshold");
    }

    fn can_post_checkpoint(&self, handle: &ChatDocHandle, reason: &str) -> bool {
        if let Some(workspace) = self.workspace()
            && let Ok(Some(chat)) = workspace.chat(&handle.chat_id)
        {
            return relay::posts_checkpoint(
                reason,
                chat.room_gen.unwrap_or(1),
                workspace.is_host(&handle.chat_id),
            );
        }
        true
    }

    async fn poll_host_checkpoint_for_rejection(&self, handle: &Arc<ChatDocHandle>) {
        if self.inner.edge_disconnected.load(Ordering::Acquire) {
            return;
        }
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        if let Some(state) = lock(&handle.relay).clone() {
            state.publish_oversized_local(&[]);
        }
        let after = lock(&handle.chat2)
            .as_ref()
            .map_or(0, |client| client.stats().head_seq);
        let Ok(bearer) = edge.bearer().await else {
            return;
        };
        let Some(frontier) = crate::chat2_checkpoint::fetch_chat2_checkpoint_frontier(
            &self.inner.http,
            &edge.url,
            &handle.chat_id,
            &bearer,
            after,
        )
        .await
        else {
            return;
        };
        if let Ok(vv) = loro::VersionVector::decode(&frontier)
            && !vv.is_empty()
        {
            handle.retire_covered_rejections(&self.inner.store, &vv);
        }
    }

    fn spawn_chat2_checkpoint(&self, handle: &Arc<ChatDocHandle>, reason: &'static str) {
        if self.inner.edge_disconnected.load(Ordering::Acquire) {
            return;
        }
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        if !self.can_post_checkpoint(handle, reason) {
            return;
        }
        if matches!(reason, "durable-rejection" | "threshold")
            && handle.checkpoint_parked_for_size()
        {
            return;
        }
        let relay_state = lock(&handle.relay).clone();
        let relay_era = reason.starts_with("relay-")
            || relay_state.as_ref().is_some_and(|state| state.relaying());
        let (stats, client_caught_up) = match &*lock(&handle.chat2) {
            Some(client) => (client.stats(), client.caught_up()),
            None if relay_era => (Default::default(), false),
            None => return,
        };
        let chat_id = handle.chat_id.clone();
        if relay_era
            && let Some(state) = &relay_state
        {
            if !state.caught_up() && client_caught_up && stats.server_known {
                state.mark_caught_up();
            }
            if !state.checkpoint_may_run() || !state.caught_up() || state.refused_as_too_large() {
                return;
            }
        }
        if handle
            .checkpointing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let in_flight = handle.checkpointing.clone();
        let publication_store = self.inner.store.clone();
        let snapshot_doc = handle.doc.clone();
        let at_floor = relay_era;
        let seq_covered = if at_floor { stats.seq_floor } else { stats.cursor };
        let mode_epoch = relay_state.as_ref().map_or(0, |state| state.mode_epoch());
        let http = self.inner.http.clone();
        let weak_note = Arc::downgrade(handle);
        let relay_host = self.clone();
        let reset = ResetFlag(in_flight);
        self.spawn_worker(async move {
            let _reset = reset;
            // Asked for while another heal was in flight, which may have landed it.
            if reason == relay::HEAL_REASON && relay_state.as_ref().is_some_and(|state| state.heal_settled()) {
                return;
            }
            // A heal the room's stored checkpoint already covers needs no upload: a
            // host back from a legacy hold that relayed nothing since its last
            // checkpoint would otherwise send the whole chat again for each old reader.
            if reason == relay::HEAL_REASON
                && let Some(state) = &relay_state
                && let Some(version) = state.heal_claim()
                && let Ok(bearer) = edge.bearer().await
            {
                let answer = crate::chat2_checkpoint::post_heal_claim(&http, &edge.url, &chat_id, &bearer, &version.encode()).await;
                state.heal_claim_answered(answer, mode_epoch);
                if answer == crate::chat2_checkpoint::HealClaim::Healed {
                    tracing::info!(chat = %chat_id, "chat2 heal: the room's checkpoint already covers it; nothing sent");
                    return;
                }
            }
            let store = publication_store.clone();
            let chat = chat_id.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let rejected = store.rejected_chat_updates(&chat).unwrap_or_default();
                let snapshot = snapshot_doc.export_snapshot().ok()?;
                let frontier = loro::LoroDoc::decode_import_blob_meta(&snapshot, true).ok()?.partial_end_vv.encode();
                let vv = loro::VersionVector::decode(&frontier).ok()?;
                let covered_rejections: Vec<String> = rejected.into_iter().filter_map(|(id, bytes)| {
                    loro::LoroDoc::decode_import_blob_meta(&bytes, true).ok()
                        .filter(|m| vv.includes_vv(&m.partial_end_vv)).map(|_| id)
                }).collect();
                Some((snapshot, frontier, covered_rejections))
            }).await;
            let Ok(Some((snapshot, frontier, covered_rejections))) = prepared else {
                return;
            };
            if !checkpoint_fits(snapshot.len()) {
                tracing::warn!(chat = %chat_id, bytes = snapshot.len(), reason, "chat2 checkpoint too big for the room; not sent");
                if let Some(handle) = weak_note.upgrade()
                    && let Ok(version) = loro::VersionVector::decode(&frontier)
                {
                    handle.park_checkpoint_too_large(version);
                }
                if let Some(state) = &relay_state {
                    state.checkpoint_refused(413, "", None);
                }
                return;
            }

            let Ok(bearer) = edge.bearer().await else {
                return;
            };
            let mut commit_flags = String::new();
            if at_floor {
                commit_flags.push_str("&atFloor=1");
            }
            if reason == relay::HEAL_REASON {
                commit_flags.push_str("&heal=1");
            }
            if !at_floor && (reason == "durable-rejection" || !covered_rejections.is_empty()) {
                commit_flags.push_str("&notify=1");
                if !edge.device_id.is_empty()
                    && let Ok(mut parsed) = reqwest::Url::parse("http://placeholder/")
                {
                    parsed.query_pairs_mut().append_pair("device", &edge.device_id);
                    if let Some(q) = parsed.query() {
                        commit_flags.push('&');
                        commit_flags.push_str(q);
                    }
                }
            }
            let Ok(_permit) = zeron_sync::budget::shared().http(zeron_sync::budget::Priority::Background).await else {
                return;
            };
            let size = snapshot.len() as u64;
            let frontier_sent = frontier.clone();
            let parts = chat2_checkpoint_parts(snapshot.len());
            match post_chat2_checkpoint(&http, &edge.url, &chat_id, &bearer, seq_covered, &frontier, &commit_flags, snapshot).await {
                Ok(()) => {
                    tracing::info!(chat = %chat_id, seq_covered, reason, size, parts, "chat2 checkpoint posted");
                    if let Some(handle) = weak_note.upgrade() {
                        handle.clear_checkpoint_too_large();
                    }
                    if let Some(state) = &relay_state
                        && let Ok(version) = loro::VersionVector::decode(&frontier_sent)
                    {
                        state.checkpoint_landed(version, reason, mode_epoch);
                    }
                    if relay_state.is_none() && reason == relay::HEAL_REASON {
                        relay_host.finish_rollback_heal(&chat_id);
                    }
                    if !covered_rejections.is_empty() {
                        if let Some(handle) = weak_note.upgrade() {
                            handle.retire_rejection_batch_ids(
                                &publication_store,
                                &covered_rejections,
                            );
                        } else {
                            for batch_id in &covered_rejections {
                                if let Err(err) =
                                    publication_store.acknowledge_chat_update(&chat_id, batch_id)
                                {
                                    tracing::warn!(%err, "chat2: checkpoint obligation retirement failed; will retry");
                                }
                            }
                        }
                    }

                    if !at_floor
                        && let Some(handle) = weak_note.upgrade()
                        && let Some(client) = &*lock(&handle.chat2)
                    {
                        client.note_checkpoint(seq_covered, size);
                    }
                }
                Err(CheckpointPost::Rejected(status, body)) => {
                    tracing::warn!(chat = %chat_id, status, %body, size, parts, "chat2 checkpoint rejected");
                    if status == 413
                        && let Some(handle) = weak_note.upgrade()
                        && let Ok(version) = loro::VersionVector::decode(&frontier_sent)
                    {
                        handle.park_checkpoint_too_large(version);
                    }
                    if status == 409
                        && relay_state.is_none()
                        && let Some(handle) = weak_note.upgrade()
                        && let Some(client) = &*lock(&handle.chat2)
                    {
                        client.refresh_checkpoint();
                    }
                    if let Some(state) = &relay_state {
                        state.checkpoint_failed();
                        state.checkpoint_refused(status, &body, weak_note.upgrade().as_deref());
                    }
                }
                Err(CheckpointPost::Failed(err)) => {
                    tracing::warn!(chat = %chat_id, error = %err, size, parts, "chat2 checkpoint POST failed");
                    if let Some(state) = &relay_state {
                        state.checkpoint_failed();
                    }
                }
            }
        });
    }

    fn evict_over_budget(&self) -> bool {
        let _opening = lock(&self.inner.opening);
        // A document in use can't be freed, so it takes no room from the idle ones.
        let evictable = |h: &Arc<ChatDocHandle>| !self.pinned(h) && !h.awaits_sync_admission();
        let mut idle: Vec<(i64, String, usize)> = lock(&self.inner.handles)
            .values()
            .filter(|h| evictable(h))
            .map(|h| {
                (
                    h.last_access.load(Ordering::Relaxed),
                    h.chat_id.clone(),
                    h.resident_estimate(),
                )
            })
            .collect();
        idle.sort_unstable();
        let mut count = idle.len();
        let mut estimate = idle.iter().map(|(_, _, bytes)| bytes).sum::<usize>();
        for (_, chat_id, bytes) in idle {
            if count <= WARM_DOC_CAP && estimate <= zeron_doc::DOC_LRU_BYTE_BUDGET {
                return false;
            }
            let evicted = {
                let mut handles = lock(&self.inner.handles);
                match handles.get(&chat_id) {
                    Some(handle) if evictable(handle) && Arc::strong_count(handle) == 1 => {
                        handles.remove(&chat_id)
                    }
                    _ => None,
                }
            };
            if let Some(handle) = evicted {
                count -= 1;
                estimate -= bytes;
                self.save_snapshot_compacted(&handle);
                tracing::debug!(chat = %handle.chat_id, "doc evicted (LRU)");
            }
        }
        count > WARM_DOC_CAP || estimate > zeron_doc::DOC_LRU_BYTE_BUDGET
    }

    fn seed_blocked(&self, handle: &Arc<ChatDocHandle>) -> bool {
        if Arc::strong_count(&handle.doc) > 1 {
            return true;
        }
        if self.is_host(&handle.chat_id) {
            let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(false);
            match handle.doc.read_commands() {
                Ok(commands) => commands
                    .iter()
                    .any(|c| c.status == SessionCommandStatus::Pending && !is_processed(&c.id)),
                Err(_) => true,
            }
        } else {
            false
        }
    }

    fn pinned(&self, handle: &Arc<ChatDocHandle>) -> bool {
        if handle.sync_started.load(Ordering::Acquire) {
            return true;
        }
        if handle.publication_failed.load(Ordering::Acquire) {
            return true;
        }
        if handle.messages_tx.receiver_count() > 0 || handle.queue_tx.receiver_count() > 0 {
            return true;
        }
        if !handle.relay_lets_socket_close() {
            return true;
        }
        if Arc::strong_count(&handle.doc) > 1 {
            return true;
        }
        if self.is_host(&handle.chat_id) {
            let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(false);
            match handle.doc.read_commands() {
                Ok(commands) => commands
                    .iter()
                    .any(|c| c.status == SessionCommandStatus::Pending && !is_processed(&c.id)),
                Err(_) => true,
            }
        } else {
            false
        }
    }

    pub fn probe_open_chats(&self) {
        let handles: Vec<Arc<ChatDocHandle>> =
            lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            if let Some(chat2) = lock(&handle.chat2).as_ref() {
                chat2.probe();
            }
        }
    }

    pub fn probe_edge_reachability(&self) {
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let url = format!("{}/health", edge.url.trim_end_matches('/'));
        let http = self.inner.http.clone();
        self.spawn_worker_on(&runtime, async move {
            let res = http
                .get(&url)
                .timeout(std::time::Duration::from_secs(3))
                .send()
                .await;
            if let Ok(res) = res
                && res.status().is_success()
            {
                zeron_sync::wake::notify_online();
            }
        });
    }

    pub fn watch_transfers(&self) -> watch::Receiver<Vec<zeron_proto::TransferProgress>> {
        self.inner.transfers.subscribe()
    }

    fn transfer_progress_set(&self, upload_id: &str, file_name: &str, done: u64, total: u64) {
        self.inner.transfers.send_modify(|list| {
            match list.iter_mut().find(|t| t.upload_id == upload_id) {
                Some(t) => {
                    t.done = done;
                    t.total = total;
                }
                None => list.push(zeron_proto::TransferProgress {
                    upload_id: upload_id.to_string(),
                    file_name: file_name.to_string(),
                    done,
                    total,
                }),
            }
        });
    }

    fn transfer_progress_clear(&self, upload_id: &str) {
        self.inner.transfers.send_modify(|list| {
            list.retain(|t| t.upload_id != upload_id);
        });
    }

    pub fn watch_connectivity(&self) -> watch::Receiver<zeron_proto::Connectivity> {
        let tx = self
            .inner
            .connectivity
            .get_or_init(|| watch::channel(self.compute_connectivity()).0);
        let rx = tx.subscribe();
        if !self.inner.connectivity_started.swap(true, Ordering::SeqCst)
            && tokio::runtime::Handle::try_current().is_ok()
        {
            let host = self.clone();
            self.spawn_worker(async move {
                let mut held = 0u32;
                loop {
                    if !host.edge_expected() {
                        if host.inner.workspace.get().is_some() {
                            std::future::pending::<()>().await;
                        }
                        host.inner.workspace_wired.notified().await;
                        continue;
                    }
                    if held >= CONNECTIVITY_SETTLE_TICKS {
                        tokio::time::sleep_until(zeron_sync::wake::next_beat(CONNECTIVITY_STEADY))
                            .await;
                    } else {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                    let next = host.compute_connectivity();
                    let healthy = connectivity_healthy(&next);
                    let changed = host.inner.connectivity.get().is_some_and(|tx| {
                        tx.send_if_modified(|cur| {
                            if *cur == next {
                                false
                            } else {
                                *cur = next;
                                true
                            }
                        })
                    });
                    let timing = lock(&host.inner.connectivity_grace).timing();
                    held = if changed || timing || !healthy { 0 } else { held.saturating_add(1) };
                }
            });
        }
        rx
    }

    fn edge_expected(&self) -> bool {
        self.inner.config.edge.is_some() || self.workspace().is_some_and(|w| w.edge_expected())
    }

    fn compute_connectivity(&self) -> zeron_proto::Connectivity {
        use zeron_proto::{ChatConnectivity, Connectivity, ConnectivityState};
        let workspace = self.workspace();
        if !self.edge_expected() {
            return Connectivity::default();
        }
        let now = std::time::Instant::now();
        let mut handles: Vec<Arc<ChatDocHandle>> =
            lock(&self.inner.handles).values().cloned().collect();
        handles.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        let mut grace = lock(&self.inner.connectivity_grace);
        grace.retain_chats(|id| handles.iter().any(|handle| handle.chat_id == id));
        let chats = handles
            .into_iter()
            .map(|handle| {
                let snapshot = ChatConnectionSnapshot::read(&handle);
                let stats = snapshot.stats.unwrap_or_default();
                let connected = !grace.degraded(
                    GraceKey::Chat(&handle.chat_id),
                    snapshot.sync_expected() && !stats.connected,
                    now,
                );
                ChatConnectivity {
                    sync_state: self.chat_sync_state_for_handle(&handle, &snapshot),
                    chat_id: handle.chat_id.clone(),
                    connected,
                    delivery_live: snapshot.delivery_live,
                    pending_pushes: stats.pending_pushes,
                }
            })
            .collect();
        let reconnect = workspace.as_ref().and_then(|w| w.reconnect_state());
        let registry_connected = workspace
            .as_ref()
            .and_then(|w| w.sync_status())
            .is_some_and(|s| s.connected);
        let path_offline =
            grace.degraded(GraceKey::OsPath, zeron_sync::wake::path_is_offline(), now);
        let registry_down = grace.degraded(GraceKey::Registry, !registry_connected, now);
        let (state, retry_at_ms, last_failure) = if path_offline {
            (
                ConnectivityState::Offline,
                0,
                reconnect.and_then(|r| r.last_failure),
            )
        } else if !registry_down {
            (ConnectivityState::Connected, 0, None)
        } else {
            let reconnect = reconnect.unwrap_or_default();
            (
                ConnectivityState::Reconnecting,
                reconnect.retry_at_ms,
                reconnect.last_failure,
            )
        };
        Connectivity {
            state,
            retry_at_ms,
            last_failure,
            chats,
        }
    }

    pub fn chat_sync_state(&self, chat_id: &str) -> zeron_proto::ChatSyncState {
        use zeron_proto::ChatSyncState as S;
        let handle = lock(&self.inner.handles).get(chat_id).cloned();
        let Some(handle) = handle else {
            return S::Local;
        };
        let snapshot = ChatConnectionSnapshot::read(&handle);
        self.chat_sync_state_for_handle(&handle, &snapshot)
    }

    fn chat_sync_state_for_handle(
        &self,
        handle: &ChatDocHandle,
        snapshot: &ChatConnectionSnapshot,
    ) -> zeron_proto::ChatSyncState {
        use zeron_proto::ChatSyncState as S;
        if handle.publication_failed.load(Ordering::Acquire) {
            return S::StorageError;
        }
        if self.inner.config.edge.is_none() {
            return S::Local;
        }
        if !snapshot.sync_started {
            return if snapshot.sync_requested && self.slot_claim(handle) != Claim::Spare {
                S::Waiting
            } else {
                S::Local
            };
        }
        match snapshot.stats {
            Some(stats) if snapshot.delivery_live && stats.pending_pushes == 0 => S::Synced,
            Some(_) if !snapshot.delivery_live && zeron_sync::wake::path_is_offline() => S::Offline,
            _ => S::Connecting,
        }
    }

    pub fn sync_resources(&self) -> serde_json::Value {
        let handles = lock(&self.inner.handles);
        let mut reasons =
            serde_json::json!({"views":0,"writers":0,"storageFailures":0,"connections":0});
        let mut waiting = 0usize;
        let mut oldest = 0i64;
        for h in handles.values() {
            if h.messages_tx.receiver_count() > 0 || h.queue_tx.receiver_count() > 0 {
                reasons["views"] = (reasons["views"].as_u64().unwrap() + 1).into();
            }
            if h.writers.load(Ordering::Acquire) > 0 {
                reasons["writers"] = (reasons["writers"].as_u64().unwrap() + 1).into();
            }
            if h.publication_failed.load(Ordering::Acquire) {
                reasons["storageFailures"] =
                    (reasons["storageFailures"].as_u64().unwrap() + 1).into();
            }
            if h.sync_started.load(Ordering::Acquire) {
                reasons["connections"] = (reasons["connections"].as_u64().unwrap() + 1).into();
            } else if h.sync_requested.load(Ordering::Acquire) {
                waiting += 1;
                oldest = oldest.max(now_ms() - h.last_access.load(Ordering::Relaxed));
            }
        }
        #[cfg(target_os = "linux")]
        let open_fds = std::fs::read_dir("/proc/self/fd")
            .ok()
            .map(|fds| fds.count());
        #[cfg(not(target_os = "linux"))]
        let open_fds: Option<usize> = None;
        #[cfg(unix)]
        let fd_limit = unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            (libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0).then_some(limit.rlim_cur as u64)
        };
        #[cfg(not(unix))]
        let fd_limit: Option<u64> = None;
        serde_json::json!({
            "budget": zeron_sync::budget::shared().stats(),
            "activeClientLimit": zeron_sync::budget::chat_slots(),
            "openDocuments": handles.len(), "waitingDocuments": waiting,
            "documentLoads": self.inner.document_loads.load(Ordering::Relaxed),
            "oldestWaitingAccessAgeMs": oldest, "retainedBy": reasons,
            "openFileDescriptors": open_fds, "fileDescriptorLimit": fd_limit,
            "durable": self.inner.store.sync_work_counts().ok().map(|(batches, jobs)| serde_json::json!({"pendingBatches": batches, "pendingJobs": jobs})),
        })
    }

    pub fn sync_statuses(&self) -> Vec<(String, Option<zeron_sync::ChatStatsSnapshot>)> {
        let handles: Vec<Arc<ChatDocHandle>> =
            lock(&self.inner.handles).values().cloned().collect();
        let mut rows: Vec<(String, Option<zeron_sync::ChatStatsSnapshot>)> = handles
            .iter()
            .map(|h| {
                (
                    h.chat_id.clone(),
                    lock(&h.chat2).as_ref().map(|client| client.stats()),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }

    /// Takes back a chat just opened whose first message could not go in.
    pub(crate) fn unopen_chat(&self, chat_id: &str) {
        if let Some(workspace) = self.workspace() {
            workspace.delete_chat(chat_id).ok();
        }
        self.purge_chat(chat_id);
    }

    pub fn purge_chat(&self, chat_id: &str) {
        let removed = lock(&self.inner.handles).remove(chat_id);
        drop(removed);
        if let Err(err) = self.inner.store.delete_snapshot(chat_id) {
            tracing::warn!(chat = %chat_id, error = %err, "snapshot delete failed");
        }
        self.inner.kept_runs.forget(chat_id);
    }

    pub fn queue_command(
        &self,
        chat_id: &str,
        payload: SessionCommandPayload,
    ) -> Result<String, EngineError> {
        self.queue_command_with_transfers(chat_id, payload, Vec::new())
    }

    pub(crate) fn pending_input(&self, chat_id: &str) -> Result<Option<String>, EngineError> {
        let handle = self.open_to_read(chat_id)?;
        let entries = handle.doc.read_entries_shared()?;
        Ok(entries.iter().rev().flat_map(|e| e.parts.iter().rev()).find_map(|part| match part {
            zeron_doc::MessagePart::Input { request_id, resolved: false, .. } => Some(request_id.clone()),
            _ => None,
        }))
    }

    pub(crate) fn mark_sent_by(&self, chat_id: &str, id: &str, by: serde_json::Value) -> Result<(), EngineError> {
        self.open(chat_id)?.doc.mark_sent_by(id, by)?;
        Ok(())
    }

    pub fn queue_command_with_transfers(
        &self,
        chat_id: &str,
        payload: SessionCommandPayload,
        transfers: Vec<crate::uploads::AttachmentTransfer>,
    ) -> Result<String, EngineError> {
        self.queue_command_aimed(chat_id, payload, transfers, true)
    }

    fn queue_command_aimed(
        &self,
        chat_id: &str,
        payload: SessionCommandPayload,
        transfers: Vec<crate::uploads::AttachmentTransfer>,
        aimed: bool,
    ) -> Result<String, EngineError> {
        tracing::debug!(target: "first_word", chat = %chat_id, "queue command");
        let handle = self.open(chat_id)?;
        if matches!(
            payload,
            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
        ) && let Some(id) = self.hold_if_needed(chat_id, &payload, &transfers)?
        {
            self.unarchive_on_send(chat_id);
            return Ok(id);
        }
        let id = new_id();
        let now = now_ms();
        let based_on = if aimed {
            handle.doc.read_entries_shared()?.last().map(|m| CommandBasedOn {
                turn_id: Some(m.id.clone()),
                frontier: None,
            })
        } else {
            None
        };
        let is_message = matches!(
            payload,
            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
        );
        let entry = SessionCommandEntry {
            id: id.clone(),
            payload,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now,
            based_on,
            expires_at: Some(now + self.command_ttl(chat_id)),
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: is_message.then(|| handle.doc.computer_generation()),
        };
        handle.doc.queue_command(&entry)?;
        if is_message {
            self.unarchive_on_send(chat_id);
        }
        self.nudge_remote_host(chat_id);
        self.spawn_command_delivery(chat_id, entry, transfers);
        Ok(id)
    }

    /// Whether the chat's open question `request_id` asks for a secret.
    pub(crate) fn input_is_secret(&self, chat_id: &str, request_id: &str) -> bool {
        let Ok(entries) = self
            .open_to_read(chat_id)
            .and_then(|handle| Ok(handle.doc.read_entries()?))
        else {
            return false;
        };
        entries.iter().flat_map(|e| &e.parts).any(|part| {
            matches!(part, MessagePart::Input { request_id: rid, questions, resolved: false, .. }
                if rid == request_id && questions.iter().any(UserInputQuestion::is_secret))
        })
    }

    /// A send revives an archived chat on every device (best-effort).
    fn unarchive_on_send(&self, chat_id: &str) {
        let Some(workspace) = self.workspace() else {
            return;
        };
        match workspace.chat(chat_id) {
            Ok(Some(chat)) if chat.archived => {
                if let Err(err) = workspace.set_chat_archived(chat_id, false) {
                    tracing::warn!(chat = %chat_id, error = %err, "unarchive on send failed");
                }
            }
            _ => {}
        }
    }

    pub fn queue_message(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<String, EngineError> {
        self.queue_message_with_behavior(chat_id, text, attachments, false)
    }

    pub fn queue_message_with_behavior(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
        hold_for_turn_end: bool,
    ) -> Result<String, EngineError> {
        self.queue_message_with_transfers(
            chat_id,
            text,
            attachments,
            hold_for_turn_end,
            Vec::new(),
        )
    }

    pub fn queue_message_with_transfers(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
        hold_for_turn_end: bool,
        transfers: Vec<crate::uploads::AttachmentTransfer>,
    ) -> Result<String, EngineError> {
        self.queue_message_with_config(
            chat_id,
            text,
            attachments,
            hold_for_turn_end,
            transfers,
            None,
        )
    }

    pub fn queue_message_with_config(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
        hold_for_turn_end: bool,
        transfers: Vec<crate::uploads::AttachmentTransfer>,
        config: Option<zeron_proto::ChatConfig>,
    ) -> Result<String, EngineError> {
        let handle = self.open(chat_id)?;
        let id = new_id();
        let item = QueuedMessage {
            id: id.clone(),
            text: queued_row_text(text, !attachments.is_empty()).to_string(),
            attachments,
            hold_for_turn_end,
            from_chat_id: None,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now_ms(),
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            computer_generation: Some(handle.doc.computer_generation()),
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
            config,
        };
        if self.hold_row_if_needed(chat_id, &item, &transfers)? {
            self.unarchive_on_send(chat_id);
            return Ok(id);
        }
        handle.doc.push_queued(&item)?;
        handle.publish_queue();
        self.spawn_row_transfers(chat_id, transfers);
        self.unarchive_on_send(chat_id);
        self.nudge_remote_host(chat_id);
        Ok(id)
    }

    /// Thread tools (d25): a peer's message lands on the target's queue tagged
    /// with its origin and goes out the way the composer's Send now does: an
    /// idle target starts a turn with it, a working one whose agent takes
    /// mid-turn input receives it at its next step, and only an agent that
    /// cannot keeps the row held for turn end. Refused for a self-send and
    /// across devices; both rows must exist. Delivered before returning, so
    /// an idle target is already Working when the sender's next
    /// `wait_threads` looks at it.
    pub async fn queue_thread_message(
        &self,
        chat_id: &str,
        from_chat_id: Option<&str>,
        text: &str,
    ) -> Result<String, EngineError> {
        self.queue_thread_message_with(chat_id, from_chat_id, text, Vec::new())
            .await
    }

    pub async fn queue_thread_message_with(
        &self,
        chat_id: &str,
        from_chat_id: Option<&str>,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<String, EngineError> {
        if from_chat_id == Some(chat_id) {
            return Err(EngineError::Other("a thread cannot message itself".into()));
        }
        let (handle, id) = self.push_thread_row(chat_id, from_chat_id, text, attachments)?;
        if let Some(from) = from_chat_id {
            self.register_follow_up(chat_id, from, &id);
        }
        self.send_thread_row(&handle, &id).await;
        Ok(id)
    }

    /// Through the queue, not the command ledger, so a message queued next cannot overtake it.
    pub fn queue_message_detached(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<String, EngineError> {
        let (handle, id) = self.push_thread_row(chat_id, None, text, attachments)?;
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (host, row) = (self.clone(), id.clone());
            self.spawn_worker_on(&runtime, async move {
                host.send_thread_row(&handle, &row).await
            });
        }
        Ok(id)
    }

    /// Like `queue_message_detached`, but a busy thread gets it after its turn instead of mid-turn.
    pub fn queue_message_after_turn(
        &self,
        chat_id: &str,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<String, EngineError> {
        let (handle, id) = self.push_thread_row(chat_id, None, text, attachments)?;
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let host = self.clone();
            self.spawn_worker_on(&runtime, async move { host.drain_queue(&handle).await });
        }
        Ok(id)
    }

    pub fn relay_to_agent(
        &self,
        chat_id: &str,
        subagent: &str,
        title: &str,
        text: &str,
    ) -> Result<String, EngineError> {
        use zeron_proto::capability_errors as refused;
        let text = text.trim();
        if text.is_empty() {
            return Err(EngineError::Refused(refused::AGENT_MESSAGE_EMPTY));
        }
        if self.moved_away(chat_id).is_some() {
            return Err(EngineError::Refused(refused::AGENT_MESSAGE_MOVED));
        }
        let sessions = self
            .sessions()
            .ok_or_else(|| EngineError::Other("sessions engine not wired".into()))?;
        let spawn = self
            .open(chat_id)?
            .doc
            .read_entries()?
            .into_iter()
            .flat_map(|entry| entry.parts)
            .find_map(|part| match part {
                MessagePart::Tool {
                    id,
                    call,
                    subagent_ref: Some(doc),
                    subagent_status,
                    ..
                } if doc == subagent && call.is_subagent_spawn() => {
                    Some((id, call, subagent_status))
                }
                _ => None,
            });
        let Some((spawn, call, status)) = spawn else {
            return Err(EngineError::Refused(refused::AGENT_MESSAGE_NO_AGENT));
        };
        if status != Some(SubagentStatus::Running) {
            return Err(EngineError::Refused(refused::AGENT_MESSAGE_FINISHED));
        }
        // A foreground agent holds the lead's turn: the message could only reach it after it ended.
        let background = matches!(&call, zeron_proto::ToolCall::Unknown { input: Some(input), .. }
            if input["run_in_background"].as_bool() == Some(true));
        if !background {
            return Err(EngineError::Refused(refused::AGENT_MESSAGE_FOREGROUND));
        }
        let agent = sessions
            .agent_id(chat_id, &spawn)
            .ok_or(EngineError::Refused(refused::AGENT_MESSAGE_UNREACHABLE))?;
        let lead = self.open(chat_id)?;
        if lead.queue_paused.load(Ordering::Acquire) {
            if lead.doc.read_queue()?.iter().any(|row| !self.is_relay_row(chat_id, row)) {
                return Err(EngineError::Refused(refused::AGENT_MESSAGE_PAUSED));
            }
            lead.queue_paused.store(false, Ordering::Release);
        }
        let prompt = zeron_proto::agent_messages::relay_message(&agent, title, text);
        let row = new_id();
        sessions.expect_relay(chat_id, &row, &spawn, text);
        let handle = match self.push_thread_row_as(&row, chat_id, None, &prompt, Vec::new()) {
            Ok(handle) => handle,
            Err(err) => {
                sessions.forget_relay(chat_id, &row);
                return Err(err);
            }
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let host = self.clone();
            self.spawn_worker_on(&runtime, async move { host.drain_queue(&handle).await });
        }
        Ok(row)
    }

    fn push_thread_row(
        &self,
        chat_id: &str,
        from_chat_id: Option<&str>,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<(Arc<ChatDocHandle>, String), EngineError> {
        let id = new_id();
        let handle = self.push_thread_row_as(&id, chat_id, from_chat_id, text, attachments)?;
        Ok((handle, id))
    }

    fn push_thread_row_as(
        &self,
        id: &str,
        chat_id: &str,
        from_chat_id: Option<&str>,
        text: &str,
        attachments: Vec<String>,
    ) -> Result<Arc<ChatDocHandle>, EngineError> {
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired".into()))?;
        let row = |id: &str| {
            workspace
                .chat(id)?
                .ok_or_else(|| EngineError::Other(format!("no such chat: {id}")))
        };
        let target = row(chat_id)?;
        if let Some(from) = from_chat_id
            && row(from)?.device_id != target.device_id
        {
            return Err(EngineError::Other(
                "threads can only message peers on the same device".into(),
            ));
        }
        let handle = self.open(chat_id)?;
        handle.doc.push_queued(&QueuedMessage {
            config: None,
            id: id.to_owned(),
            text: text.to_string(),
            attachments,
            hold_for_turn_end: true,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now_ms(),
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            from_chat_id: from_chat_id.map(str::to_owned),
            computer_generation: Some(handle.doc.computer_generation()),
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: from_chat_id.is_none(),
        })?;
        handle.publish_queue();
        self.unarchive_on_send(chat_id);
        self.nudge_remote_host(chat_id);
        Ok(handle)
    }

    async fn send_thread_row(&self, handle: &Arc<ChatDocHandle>, id: &str) {
        match self.steer_queued_now(&handle.chat_id, id).await {
            Ok(true) => {}
            Ok(false) | Err(_) => self.drain_queue(handle).await,
        }
    }

    pub fn last_person_message(&self, chat_id: &str) -> Result<Option<String>, EngineError> {
        Ok(self
            .open_to_read(chat_id)?
            .doc
            .read_entries()?
            .into_iter()
            .rev()
            .filter(|entry| {
                entry.role == MessageRole::User
                    && entry.from_chat_id.is_none()
                    && entry.answers_request_id.is_none()
                    && !entry.fork_import
            })
            .map(|entry| crate::sessions::entry_text(&entry))
            .find(|said| {
                ![zeron_proto::RESUME_PROMPT, zeron_proto::PLAN_APPROVED_PROMPT].contains(&said.as_str())
                    && zeron_proto::agent_messages::relayed(said).is_none()
            }))
    }

    pub fn last_user_entry(&self, chat_id: &str) -> Result<Option<String>, EngineError> {
        Ok(self
            .open_to_read(chat_id)?
            .doc
            .read_entries()?
            .into_iter()
            .rev()
            .find(|entry| entry.role == MessageRole::User)
            .map(|entry| entry.id))
    }

    pub async fn start_deferred(&self, chat_id: &str) {
        match self.open(chat_id) {
            Ok(handle) => self.drain_queue(&handle).await,
            Err(error) => tracing::warn!(chat = %chat_id, %error, "deferred start failed"),
        }
    }

    fn defers(&self, chat_id: &str, route: Option<&zeron_proto::ChildRoute>) -> bool {
        route
            .and_then(|route| route.wait_until)
            .filter(|at| *at > now_ms())
            .is_some_and(|at| {
                self.sessions()
                    .is_some_and(|sessions| sessions.defer_start(chat_id, at))
            })
    }

    pub async fn resume_after_limit(
        &self,
        continuation: &crate::resume_schedule::Continuation,
    ) -> Result<bool, EngineError> {
        if self.continuation_open(&continuation.chat_id)
            && self
                .since_user(&continuation.chat_id, continuation.after_user.as_deref())
                .await?
                == Since::Quiet
            && let Some(sessions) = self.sessions()
            && !sessions.compact_before_resume(&continuation.chat_id).await
        {
            return Ok(false);
        }
        self.queue_continuation(continuation).await
    }

    fn continuation_open(&self, chat_id: &str) -> bool {
        let busy = self.sessions().is_some_and(|sessions| {
            sessions.session_status(chat_id).is_some_and(|session| {
                matches!(
                    session.status,
                    zeron_proto::SessionStatus::Working | zeron_proto::SessionStatus::AwaitingInput
                )
            })
        });
        let closed = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
            .is_none_or(|chat| chat.archived || zeron_proto::handoff::move_closes(&chat).is_some());
        !busy && !closed
    }

    pub async fn queue_continuation(
        &self,
        continuation: &crate::resume_schedule::Continuation,
    ) -> Result<bool, EngineError> {
        let chat_id = continuation.chat_id.as_str();
        if !self.continuation_open(chat_id) {
            return Ok(false);
        }
        let handle = self.open(chat_id)?;
        let drain = handle.drain_lock.lock().await;
        if self.since_user_locked(&handle, continuation.after_user.as_deref())? != Since::Quiet {
            return Ok(false);
        }
        self.queue_message(chat_id, zeron_proto::RESUME_PROMPT, Vec::new())?;
        drop(drain);
        self.drain_queue(&handle).await;
        Ok(true)
    }

    pub(crate) async fn since_user(
        &self,
        chat_id: &str,
        after_user: Option<&str>,
    ) -> Result<Since, EngineError> {
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        self.since_user_locked(&handle, after_user)
    }

    /// Call under the drain lock: a drain takes a row before it writes its user entry.
    fn since_user_locked(
        &self,
        handle: &ChatDocHandle,
        after_user: Option<&str>,
    ) -> Result<Since, EngineError> {
        Ok(
            if self.last_user_entry(&handle.chat_id)?.as_deref() != after_user {
                Since::Newer
            } else if !handle.doc.read_queue()?.is_empty() {
                Since::Queued
            } else {
                Since::Quiet
            },
        )
    }

    /// `owed` is asked under the drain lock, once nothing newer is in the chat.
    pub async fn queue_auto_continue(
        &self,
        chat_id: &str,
        text: &str,
        after_user: Option<&str>,
        owed: impl FnOnce() -> bool,
    ) -> Result<bool, EngineError> {
        let handle = self.open(chat_id)?;
        let drain = handle.drain_lock.lock().await;
        if self.since_user_locked(&handle, after_user)? != Since::Quiet
            || self.moved_away(chat_id).is_some()
            || !owed()
        {
            return Ok(false);
        }
        handle.doc.push_queued(&QueuedMessage {
            config: None,
            id: new_id(),
            text: text.to_string(),
            attachments: Vec::new(),
            hold_for_turn_end: false,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now_ms(),
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            from_chat_id: Some(chat_id.to_string()),
            computer_generation: Some(handle.doc.computer_generation()),
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
        })?;
        drop(drain);
        handle.publish_queue();
        self.drain_queue(&handle).await;
        Ok(true)
    }

    /// Thread tools: the inter-thread rows waiting on `chat_id`, moved into
    /// its transcript as read user entries. A waiting agent asked for them
    /// mid-turn; a person's own queued rows stay where they are.
    pub fn take_thread_messages(&self, chat_id: &str) -> Result<Vec<QueuedMessage>, EngineError> {
        let handle = self.open(chat_id)?;
        let waiting: Vec<QueuedMessage> = handle
            .doc
            .read_queue()?
            .into_iter()
            .filter(|row| {
                (row.from_chat_id
                    .as_deref()
                    .is_some_and(|from| from != chat_id)
                    || zeron_proto::is_client_chat(chat_id))
                    && row.delivery_gate.is_none()
            })
            .collect();
        let mut taken = Vec::new();
        for row in waiting {
            let Some(item) = handle.doc.take_queued(&row.id)? else {
                continue;
            };
            handle.write_user_message_from(
                &item.id,
                &item.text,
                item.issued_at.min(now_ms()),
                item.from_chat_id.as_deref(),
            )?;
            // The row's last-message marker moves as it does for a dispatched
            // prompt, so the sidebar's unseen mark fires for a taken message.
            if let Some(workspace) = self.workspace() {
                workspace.note_message(chat_id, &item.text);
            }
            taken.push(item);
        }
        if !taken.is_empty() {
            handle.publish_queue();
            self.save_snapshot(&handle);
        }
        Ok(taken)
    }

    /// Thread tools: open a peer chat in the creator's project (its cwd and
    /// run configuration without its profile, with any of
    /// harness/model/reasoning overridden and `profile` applied if asked) or
    /// in another project on the creator's device
    /// (that project's folder), stamped `createdByChatId`, and hand it
    /// `prompt` as a message from the creator. `cwd` overrides the folder
    /// with an existing directory.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_thread(
        &self,
        from_chat_id: &str,
        prompt: &str,
        title: Option<&str>,
        harness: Option<zeron_proto::HarnessId>,
        model: Option<&str>,
        reasoning: Option<zeron_proto::ReasoningLevel>,
        profile: &ProfileParams,
        space_id: Option<&str>,
        cwd: Option<&str>,
        limits: crate::registry::DelegationSettings,
    ) -> Result<String, EngineError> {
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired".into()))?;
        let from = workspace
            .chat(from_chat_id)?
            .ok_or_else(|| EngineError::Other(format!("no such chat: {from_chat_id}")))?;
        if let Some(space_id) = space_id {
            space_on_device(workspace, space_id, &from.device_id)?;
        }
        let cwd = cwd.map(str::trim).filter(|cwd| !cwd.is_empty());
        if let Some(cwd) = cwd
            && !Path::new(cwd).is_dir()
        {
            return Err(EngineError::Other(format!("cwd {cwd} is not a directory")));
        }
        let admitting = self.inner.delegation_lock.lock().await;
        self.admit_start(&workspace.read_chats()?, &from, limits)?;
        let config = self.derived_config(&from, harness, model, reasoning, profile)?;
        let chat_id = new_id();
        let (space_id, cwd) = match (space_id, cwd) {
            (_, Some(cwd)) => (space_id.or(from.space_id.as_deref()), Some(cwd.to_string())),
            (Some(space_id), None) => (Some(space_id), None),
            (None, None) => (from.space_id.as_deref(), from.cwd.clone()),
        };
        let place = Place { space: space_id, device: Some(&from.device_id), host: None, cwd };
        let opened = ThreadRecord::made_by(from_chat_id, None);
        workspace.open_at(&chat_id, place, config, Some(opened), None)?;
        let _starting = self.reserve_peer_start(&chat_id);
        drop(admitting);
        if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
            workspace.rename_chat(&chat_id, title)?;
        }
        if let Some(sessions) = self.sessions() {
            sessions.bind_delegate(from_chat_id, prompt, &chat_id);
        }
        if let Err(err) = self
            .queue_thread_message(&chat_id, Some(from_chat_id), prompt)
            .await
        {
            self.unopen_chat(&chat_id);
            return Err(err);
        }
        Ok(chat_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn continue_in_new_thread(
        &self,
        source_chat_id: &str,
        chat_id: &str,
        harness: Option<zeron_proto::HarnessId>,
        model: Option<&str>,
        reasoning: Option<zeron_proto::ReasoningLevel>,
        profile: &ProfileParams,
        space_id: Option<&str>,
        packet: &str,
        pointer: impl FnOnce(
            &zeron_proto::Chat,
            &str,
            Option<&zeron_proto::ChatConfig>,
        ) -> Option<String>,
    ) -> Result<zeron_proto::Chat, EngineError> {
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired".into()))?;
        if let Some(existing) = workspace.chat(chat_id)? {
            return Ok(existing);
        }
        let source = workspace
            .chat(source_chat_id)?
            .ok_or_else(|| EngineError::Other(format!("no such chat: {source_chat_id}")))?;
        let space = space_id
            .map(|space_id| space_on_device(workspace, space_id, &source.device_id))
            .transpose()?;
        let config = self.derived_config(&source, harness, model, reasoning, profile)?;
        let from = self.harness_for(source_chat_id);
        let harness = config.as_ref().map_or(from, |config| config.harness);
        let title = source
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or("chat")
            .to_string();
        let (packet, kind) = match space
            .is_some()
            .then(|| pointer(&source, &title, config.as_ref()))
            .flatten()
        {
            Some(pointer) => (pointer, zeron_doc::HandoffKind::Pointer),
            None => (packet.to_string(), zeron_doc::HandoffKind::Text),
        };
        let chat = workspace.create_handoff_chat(&source, chat_id, from, config, space.as_ref())?;
        let route = zeron_doc::HandoffRoute {
            from_harness: Some(from),
            from_model: source.config.and_then(|config| config.model),
            to_model: chat.config.as_ref().and_then(|config| config.model.clone()),
            source_chat_id: Some(source.id),
            source_title: Some(title.clone()),
            kind,
        };
        let noted = self.open(chat_id).and_then(|handle| {
            Ok(handle.write_system_note_with(
                &new_id(),
                &format!("Continued from {title}."),
                None,
                Some((harness, &packet, route)),
                now_ms(),
            )?)
        });
        if let Err(err) = noted {
            self.unopen_chat(chat_id);
            return Err(err);
        }
        if let Some(space) = &space {
            let note = format!(
                "Handed off to {} › {}",
                space.display_name(),
                chat.title.as_deref().unwrap_or("chat")
            );
            if let Err(err) = self.open(source_chat_id).and_then(|handle| {
                Ok(handle.write_system_note(&new_id(), &note, None, now_ms())?)
            }) {
                tracing::warn!(chat = %source_chat_id, error = %err, "handoff source note failed");
            }
        }
        Ok(chat)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn adopt_moved_chat(
        &self,
        chat_id: &str,
        source_chat_id: &str,
        source_title: &str,
        from: zeron_proto::HarnessId,
        from_model: Option<String>,
        config: Option<zeron_proto::ChatConfig>,
        place: crate::workspace_host::HandoffPlace,
        packet: &str,
        continuation: Option<&str>,
    ) -> Result<zeron_proto::Chat, EngineError> {
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired".into()))?;
        let harness = config.as_ref().map_or(from, |config| config.harness);
        let chat = workspace.create_moved_chat(source_title, chat_id, from, config, place)?;
        let route = zeron_doc::HandoffRoute {
            from_harness: Some(from),
            from_model,
            to_model: chat.config.as_ref().and_then(|config| config.model.clone()),
            source_chat_id: Some(source_chat_id.to_string()),
            source_title: Some(source_title.to_string()),
            kind: zeron_doc::HandoffKind::Text,
        };
        let noted = self.open(chat_id).and_then(|handle| {
            Ok(handle.write_system_note_with(
                &new_id(),
                &format!("Continued from {source_title}."),
                None,
                Some((harness, packet, route)),
                now_ms(),
            )?)
        });
        if let Err(err) = noted {
            self.unopen_chat(chat_id);
            return Err(err);
        }
        if let Some(text) = continuation.map(str::trim).filter(|text| !text.is_empty())
            && let Err(err) = self.queue_auto_continue(chat_id, text, None, || true).await
        {
            tracing::warn!(chat = %chat_id, error = %err, "moved chat's continuation failed to queue");
        }
        Ok(chat)
    }

    /// Retype a queued message. Empty text deletes the row — emptying the box
    /// is how you say "drop it". `false` when the row is already gone.
    pub fn update_queued_message(
        &self,
        chat_id: &str,
        id: &str,
        text: &str,
    ) -> Result<bool, EngineError> {
        let handle = self.open(chat_id)?;
        let relay = handle
            .doc
            .read_queue()?
            .into_iter()
            .find(|item| item.id == id)
            .is_some_and(|item| self.is_relay_row(chat_id, &item));
        if relay && !text.trim().is_empty() {
            return Err(EngineError::Other(RELAY_NOT_EDITABLE.into()));
        }
        let changed = handle.doc.set_queued_text(id, text, now_ms())?;
        if changed {
            handle.publish_queue();
            self.settle_dropped_relay(chat_id, id);
        }
        Ok(changed)
    }

    fn is_relay_row(&self, chat_id: &str, item: &QueuedMessage) -> bool {
        (item.engine_sent && zeron_proto::agent_messages::relayed(&item.text).is_some())
            || self
                .sessions()
                .is_some_and(|sessions| sessions.relay_expected(chat_id, &item.id))
    }

    fn settle_dropped_relay(&self, chat_id: &str, row: &str) {
        let Some(sessions) = self.sessions() else {
            return;
        };
        let Some((spawn, text)) = sessions.waiting_relay(chat_id, row) else {
            return;
        };
        let running = self
            .open_to_read(chat_id)
            .ok()
            .and_then(|lead| lead.doc.read_entries().ok())
            .is_some_and(|entries| {
                entries.into_iter().flat_map(|entry| entry.parts).any(|part| {
                    matches!(
                        part,
                        MessagePart::Tool {
                            id,
                            subagent_status: Some(SubagentStatus::Running),
                            ..
                        } if id == spawn
                    )
                })
            });
        self.write_relay_not_sent(chat_id, &spawn, row, &text, !running);
        sessions.forget_relay(chat_id, row);
    }

    pub(crate) fn settle_cut_off_relay(&self, chat_id: &str, spawn: &str, row: &str, text: &str) {
        if !self.is_host(chat_id) || self.moved_away(chat_id).is_some() {
            return;
        }
        if let Ok(lead) = self.open(chat_id)
            && lead.doc.remove_queued(row).unwrap_or(false)
        {
            if lead.doc.read_queue().is_ok_and(|queue| queue.is_empty()) {
                lead.queue_frozen_by_recovery
                    .store(false, Ordering::Release);
                lead.queue_paused.store(false, Ordering::Release);
            }
            lead.publish_queue();
            self.save_snapshot(&lead);
        }
        let entry = zeron_proto::agent_messages::relay_entry_id(row);
        let written = self
            .open(&crate::sessions::subagent_doc_id(chat_id, spawn))
            .ok()
            .and_then(|agent| agent.doc.read_entries().ok())
            .is_some_and(|entries| entries.iter().any(|e| e.id == entry));
        if !written {
            self.write_relay_not_sent(chat_id, spawn, row, text, true);
        }
    }

    pub(crate) fn save_relay_outcome(&self, doc_id: &str) {
        if let Ok(handle) = self.open(doc_id) {
            self.durable_now(&handle);
        }
    }

    /// The relay ledger forgets a relay right after its outcome entry; without a durable outbox the entry would wait for the coalesced save.
    fn durable_now(&self, handle: &ChatDocHandle) {
        if self.inner.config.edge.is_none() || handle.room_gen < 2 {
            self.save_snapshot(handle);
        }
    }

    pub(crate) fn write_relay_not_sent(
        &self,
        chat_id: &str,
        spawn: &str,
        row: &str,
        text: &str,
        frozen: bool,
    ) {
        let doc_id = crate::sessions::subagent_doc_id(chat_id, spawn);
        let handle = match self.open(&doc_id) {
            Ok(handle) => handle,
            Err(err) => {
                tracing::warn!(doc = %doc_id, error = %err, "relay outcome not written");
                return;
            }
        };
        let doc = handle.writer();
        let entry = SessionMessageEntry {
            id: zeron_proto::agent_messages::relay_entry_id(row),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.to_owned(),
            }],
            created_at: now_ms(),
            device_id: self.inner.config.device_id.clone(),
            status: Some(MessageStatus::Aborted),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        };
        if let Err(err) = doc.push_message(&entry) {
            tracing::warn!(doc = %doc_id, error = %err, "relay outcome not written");
            return;
        }
        self.durable_now(&handle);
        // A finished agent's tab reads its uploaded transcript first, which lacks this entry.
        if frozen
            && let Ok(entries) = doc.read_entries()
            && let Ok(json) = serde_json::to_string(&zeron_doc::join_continuation_entries(entries))
        {
            self.upload_tool_sidecar(
                chat_id,
                zeron_doc::SidecarPayload {
                    part_id: doc_id,
                    output: Some(json),
                    diff: None,
                },
            );
        }
    }

    /// Reorder a queued message (drag, or the up/down buttons).
    pub fn move_queued_message(
        &self,
        chat_id: &str,
        id: &str,
        to_index: usize,
    ) -> Result<bool, EngineError> {
        let handle = self.open(chat_id)?;
        let changed = handle.doc.move_queued(id, to_index)?;
        if changed {
            handle.publish_queue();
        }
        Ok(changed)
    }

    pub async fn remove_queued_message(
        &self,
        chat_id: &str,
        id: &str,
    ) -> Result<bool, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        let removed = handle.doc.remove_queued(id)?;
        if removed {
            handle.publish_queue();
            self.settle_dropped_relay(chat_id, id);
        }
        Ok(removed)
    }

    pub async fn begin_queued_message_edit(
        &self,
        chat_id: &str,
        id: &str,
        owner_device_id: &str,
        owner_instance_id: &str,
    ) -> Result<BeginQueueEditOutcome, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        let now = now_ms();
        let Some(item) = handle
            .doc
            .read_queue()?
            .into_iter()
            .find(|item| item.id == id)
        else {
            return Ok(BeginQueueEditOutcome::Missing);
        };
        if self.is_relay_row(chat_id, &item) {
            return Err(EngineError::Other(RELAY_NOT_EDITABLE.into()));
        }
        // The same editor asking again (its Acquired reply was lost to a
        // dropped app socket, or it reopened the chat) takes its own lease
        // over: refusing it locked a person out of their own message for a
        // whole lease, told it was "being edited on another device".
        if let Some(QueueDeliveryGate::Editing {
            owner_device_id: held_device,
            owner_instance_id: held_instance,
            expires_at_ms,
            ..
        }) = &item.delivery_gate
            && *expires_at_ms > now
            && !(held_device == owner_device_id && held_instance == owner_instance_id)
        {
            return Ok(BeginQueueEditOutcome::Locked {
                owner_device_id: held_device.clone(),
                expires_at_ms: *expires_at_ms,
            });
        }

        let lease_id = new_id();
        let expires_at_ms = now + QUEUE_EDIT_LEASE_MS;
        let gate = QueueDeliveryGate::Editing {
            lease_id: lease_id.clone(),
            owner_device_id: owner_device_id.to_string(),
            owner_instance_id: owner_instance_id.to_string(),
            acquired_at_ms: now,
            expires_at_ms,
            base_text_hash: queue_text_hash(&item.text),
        };
        let base_text_hash = queue_text_hash(&item.text);
        if !handle.doc.set_queued_delivery_gate(id, Some(&gate))? {
            return Ok(BeginQueueEditOutcome::Missing);
        }
        handle.publish_queue();
        self.save_snapshot(&handle);
        self.arm_queue_edit_expiry(&handle, id, &lease_id, expires_at_ms);
        Ok(BeginQueueEditOutcome::Acquired {
            lease_id,
            text: item.text,
            attachments: item.attachments,
            base_text_hash,
            expires_at_ms,
        })
    }

    pub async fn renew_queued_message_edit(
        &self,
        chat_id: &str,
        id: &str,
        lease_id: &str,
    ) -> Result<RenewQueueEditOutcome, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        let now = now_ms();
        let Some(item) = handle
            .doc
            .read_queue()?
            .into_iter()
            .find(|item| item.id == id)
        else {
            return Ok(RenewQueueEditOutcome::Missing);
        };
        let QueueDeliveryGate::Editing {
            lease_id: current,
            owner_device_id,
            owner_instance_id,
            acquired_at_ms,
            expires_at_ms,
            base_text_hash,
        } = item
            .delivery_gate
            .unwrap_or(QueueDeliveryGate::ReviewRequired {
                previous_lease_id: String::new(),
                owner_device_id: String::new(),
                since_ms: now,
                base_text_hash: String::new(),
            })
        else {
            return Ok(RenewQueueEditOutcome::Lost);
        };
        if current != lease_id || expires_at_ms <= now {
            if current == lease_id && expires_at_ms <= now {
                let review = QueueDeliveryGate::ReviewRequired {
                    previous_lease_id: current,
                    owner_device_id,
                    since_ms: now,
                    base_text_hash,
                };
                let _ = handle.doc.set_queued_delivery_gate(id, Some(&review));
                handle.publish_queue();
                self.save_snapshot(&handle);
            }
            return Ok(RenewQueueEditOutcome::Lost);
        }
        let expires_at_ms = now + QUEUE_EDIT_LEASE_MS;
        let renewed = QueueDeliveryGate::Editing {
            lease_id: current,
            owner_device_id,
            owner_instance_id,
            acquired_at_ms,
            expires_at_ms,
            base_text_hash,
        };
        if !handle.doc.set_queued_delivery_gate(id, Some(&renewed))? {
            return Ok(RenewQueueEditOutcome::Missing);
        }
        handle.publish_queue();
        self.arm_queue_edit_expiry(&handle, id, lease_id, expires_at_ms);
        Ok(RenewQueueEditOutcome::Renewed { expires_at_ms })
    }

    pub async fn finish_queued_message_edit(
        &self,
        chat_id: &str,
        id: &str,
        lease_id: &str,
        action: FinishQueueEditAction,
        text: Option<&str>,
        expected_text_hash: Option<&str>,
    ) -> Result<FinishQueueEditOutcome, EngineError> {
        self.finish_queued_message_edit_with_attachments(
            chat_id,
            id,
            lease_id,
            action,
            text,
            expected_text_hash,
            None,
        )
        .await
    }

    pub async fn finish_queued_message_edit_with_attachments(
        &self,
        chat_id: &str,
        id: &str,
        lease_id: &str,
        action: FinishQueueEditAction,
        text: Option<&str>,
        expected_text_hash: Option<&str>,
        attachments: Option<&[String]>,
    ) -> Result<FinishQueueEditOutcome, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        if action == FinishQueueEditAction::Commit
            && (text.is_none() || expected_text_hash.is_none())
        {
            return Err(EngineError::Other(
                "commit requires text and expectedTextHash".into(),
            ));
        }
        let handle = self.open(chat_id)?;
        let outcome = {
            let _drain = handle.drain_lock.lock().await;
            let Some(item) = handle
                .doc
                .read_queue()?
                .into_iter()
                .find(|item| item.id == id)
            else {
                return Ok(FinishQueueEditOutcome::Missing);
            };
            let (current_lease, base_text_hash) = match &item.delivery_gate {
                Some(QueueDeliveryGate::Editing {
                    lease_id,
                    base_text_hash,
                    ..
                }) => (lease_id, base_text_hash),
                Some(QueueDeliveryGate::ReviewRequired {
                    previous_lease_id,
                    base_text_hash,
                    ..
                }) => (previous_lease_id, base_text_hash),
                None => return Ok(FinishQueueEditOutcome::Lost),
            };
            if current_lease != lease_id {
                return Ok(FinishQueueEditOutcome::Lost);
            }
            if action == FinishQueueEditAction::Commit
                && (expected_text_hash != Some(base_text_hash.as_str())
                    || queue_text_hash(&item.text) != *base_text_hash)
            {
                return Ok(FinishQueueEditOutcome::Conflict {
                    current_text: item.text,
                });
            }

            let replacement = match action {
                FinishQueueEditAction::Commit => Some(queued_row_text(
                    text.unwrap_or_default(),
                    attachments.map_or(!item.attachments.is_empty(), |kept| !kept.is_empty()),
                )),
                FinishQueueEditAction::Cancel | FinishQueueEditAction::ReleaseUnchanged => None,
                FinishQueueEditAction::Discard => Some(""),
            };
            if !handle.doc.finish_queued_edit_with_attachments(
                id,
                replacement,
                if action == FinishQueueEditAction::Commit {
                    attachments
                } else {
                    None
                },
                now_ms(),
            )? {
                return Ok(FinishQueueEditOutcome::Missing);
            }
            handle.publish_queue();
            self.save_snapshot(&handle);
            match action {
                FinishQueueEditAction::Commit => FinishQueueEditOutcome::Committed,
                FinishQueueEditAction::Cancel => FinishQueueEditOutcome::Cancelled,
                FinishQueueEditAction::Discard => FinishQueueEditOutcome::Discarded,
                FinishQueueEditAction::ReleaseUnchanged => FinishQueueEditOutcome::Released,
            }
        };
        self.drain_queue(&handle).await;
        Ok(outcome)
    }

    fn arm_existing_queue_edit_expiries(&self, handle: &Arc<ChatDocHandle>) {
        let Ok(queue) = handle.doc.read_queue() else {
            return;
        };
        for item in queue {
            if let Some(QueueDeliveryGate::Editing {
                lease_id,
                expires_at_ms,
                ..
            }) = item.delivery_gate
            {
                self.arm_queue_edit_expiry(handle, &item.id, &lease_id, expires_at_ms);
            }
        }
    }

    fn arm_queue_edit_expiry(
        &self,
        handle: &Arc<ChatDocHandle>,
        id: &str,
        lease_id: &str,
        expires_at_ms: i64,
    ) {
        let delay_ms = expires_at_ms.saturating_sub(now_ms()).max(0) as u64;
        let host = self.clone();
        let handle = handle.clone();
        let id = id.to_string();
        let lease_id = lease_id.to_string();
        self.spawn_worker(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            host.expire_queued_message_edit(&handle, &id, &lease_id, expires_at_ms)
                .await;
        });
    }

    async fn expire_queued_message_edit(
        &self,
        handle: &Arc<ChatDocHandle>,
        id: &str,
        lease_id: &str,
        scheduled_expires_at_ms: i64,
    ) {
        let changed = {
            let _drain = handle.drain_lock.lock().await;
            let Ok(queue) = handle.doc.read_queue() else {
                return;
            };
            let Some(item) = queue.into_iter().find(|item| item.id == id) else {
                return;
            };
            let Some(QueueDeliveryGate::Editing {
                lease_id: current_lease_id,
                owner_device_id,
                expires_at_ms,
                base_text_hash,
                ..
            }) = item.delivery_gate
            else {
                return;
            };
            if current_lease_id != lease_id
                || expires_at_ms != scheduled_expires_at_ms
                || expires_at_ms > now_ms()
            {
                return;
            }
            let review = QueueDeliveryGate::ReviewRequired {
                previous_lease_id: current_lease_id,
                owner_device_id,
                since_ms: now_ms(),
                base_text_hash,
            };
            let Ok(changed) = handle.doc.set_queued_delivery_gate(id, Some(&review)) else {
                return;
            };
            if changed {
                handle.publish_queue();
                self.save_snapshot(handle);
            }
            changed
        };
        if changed {
            self.drain_queue(handle).await;
        }
    }

    pub async fn send_queued_now(&self, chat_id: &str, id: &str) -> Result<bool, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        self.interrupt_with_row(&handle, id).await
    }

    /// [`Self::send_queued_now`] for a caller that holds the drain lock.
    async fn interrupt_with_row(
        &self,
        handle: &Arc<ChatDocHandle>,
        id: &str,
    ) -> Result<bool, EngineError> {
        let Some(candidate) = handle
            .doc
            .read_queue()?
            .into_iter()
            .find(|item| item.id == id)
        else {
            return Ok(false);
        };
        if candidate.delivery_gate.is_some() {
            return Err(EngineError::Other(
                "queued message is blocked for editing or review".into(),
            ));
        }
        if !self.missing_row_attachments(&candidate).is_empty() {
            return self.send_once_files_land(handle, id, QueueSendNow::Interrupt);
        }
        let Some(item) = handle.doc.take_queued(id)? else {
            return Ok(false);
        };
        let was_paused = handle.queue_paused.swap(false, Ordering::AcqRel);
        handle.publish_queue();
        if let Err(err) = self
            .dispatch_queued(handle, &item, QueueSend::Interrupt)
            .await
        {
            if was_paused {
                handle.queue_paused.store(true, Ordering::Release);
            }
            let _ = handle.doc.insert_queued(0, &item);
            handle.publish_queue();
            return Err(err);
        }
        Ok(true)
    }

    /// A submit that asked to steer. Every refusal (agent without mid-turn
    /// input, attachments, a failed dispatch that already put the row back)
    /// degrades to the plain queue the row was just appended to, so the
    /// caller never has to unwind anything.
    pub async fn steer_queued_on_submit(&self, chat_id: &str, id: &str) {
        // A remote submit syncs the row to the host, which drains it; only the
        // host can steer, so its refusal is routine, not a downgrade.
        if !self.is_host(chat_id) {
            return;
        }
        if let Err(err) = self.steer_queued_now(chat_id, id).await {
            tracing::warn!(chat = %chat_id, error = %err, "steer on submit left the row queued");
        }
    }

    /// Promote one held row without ever interrupting a turn. A live,
    /// steerable turn receives it as steering; if that turn has already ended,
    /// it starts normally as the next turn. Turn-boundary providers retain it
    /// in their mailbox until ready. Attachments ride the steer like a first
    /// turn: inlined by harnesses that can, path refs in the prompt trailer
    /// for the rest.
    /// One whose files from another device haven't landed yet stays queued,
    /// marked to go the moment they do.
    pub async fn steer_queued_now(&self, chat_id: &str, id: &str) -> Result<bool, EngineError> {
        if !self.is_host(chat_id) {
            return Err(EngineError::Other(format!(
                "device {} does not host chat {chat_id}",
                self.inner.config.device_id
            )));
        }
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        self.steer_with_row(&handle, id).await
    }

    /// [`Self::steer_queued_now`] for a caller that holds the drain lock.
    async fn steer_with_row(
        &self,
        handle: &Arc<ChatDocHandle>,
        id: &str,
    ) -> Result<bool, EngineError> {
        let chat_id = handle.chat_id.as_str();
        let Some(candidate) = handle
            .doc
            .read_queue()?
            .into_iter()
            .find(|item| item.id == id)
        else {
            return Ok(false);
        };
        if candidate.delivery_gate.is_some() {
            return Err(EngineError::Other(
                "queued message is blocked for editing or review".into(),
            ));
        }
        let awaits_files = !self.missing_row_attachments(&candidate).is_empty();
        let goes_next = self.sessions().is_some_and(|sessions| {
            sessions.defers_to_turn_end(chat_id, None)
                // What Zeron or another chat sends while a Tandem executor works waits for its hand-back.
                || (sessions.tandem().executing(chat_id) && !from_the_person(&candidate))
                || candidate
                    .config
                    .as_ref()
                    .is_some_and(|cfg| !sessions.live_run_matches_config(chat_id, cfg))
        });
        if goes_next && !awaits_files {
            let Some(item) = handle.doc.take_queued(id)? else {
                return Ok(false);
            };
            handle
                .doc
                .insert_queued(handle.steer_slot(&item.id)?, &item)?;
            handle.queue_paused.store(false, Ordering::Release);
            handle.publish_queue();
            return Ok(true);
        }
        if !goes_next
            && self.sessions().is_some_and(|sessions| {
                sessions.turn_in_flight(chat_id)
                    && !sessions.steers_mid_turn(self.harness_for(chat_id))
            })
        {
            return Err(EngineError::Other(
                "the selected agent cannot accept mid-turn steering".into(),
            ));
        }
        if awaits_files {
            return self.send_once_files_land(handle, id, QueueSendNow::Steer);
        }
        let Some(item) = handle.doc.take_queued(id)? else {
            return Ok(false);
        };
        let was_paused = handle.queue_paused.swap(false, Ordering::AcqRel);
        handle.publish_queue();
        if let Err(err) = self.dispatch_queued(handle, &item, QueueSend::Steer).await {
            if was_paused {
                handle.queue_paused.store(true, Ordering::Release);
            }
            let _ = handle.doc.insert_queued(0, &item);
            handle.publish_queue();
            return Err(err);
        }
        Ok(true)
    }

    /// A row asked to go now before its files are here goes next, and says so
    /// on every device, until [`Self::settle_awaited_files`] sends it.
    fn send_once_files_land(
        &self,
        handle: &Arc<ChatDocHandle>,
        id: &str,
        how: QueueSendNow,
    ) -> Result<bool, EngineError> {
        if !handle.doc.set_queued_send_now(id, Some(how))? {
            return Ok(false);
        }
        if how == QueueSendNow::Interrupt {
            lock(&handle.interrupts).insert(id.to_string(), self.turn_running(&handle.chat_id));
        }
        handle.doc.set_queued_awaiting_files(id, true)?;
        let ahead = {
            let steered = lock(&handle.steered_rows);
            handle
                .doc
                .read_queue()?
                .iter()
                .take_while(|row| {
                    row.id != id && (row.send_now.is_some() || steered.contains(&row.id))
                })
                .count()
        };
        handle.doc.move_queued(id, ahead)?;
        handle.publish_queue();
        self.arm_attachment_wait(handle);
        Ok(true)
    }

    fn turn_running(&self, chat_id: &str) -> Option<i64> {
        self.sessions()
            .filter(|sessions| sessions.turn_in_flight(chat_id))
            .and_then(|sessions| sessions.turn_started_ms(chat_id))
    }

    /// An interrupt belongs to the turn it was asked in: with another one
    /// running, the row is only next.
    fn interrupt_outlived(&self, handle: &Arc<ChatDocHandle>, id: &str) -> bool {
        let Some(running) = self.turn_running(&handle.chat_id) else {
            return false;
        };
        if lock(&handle.interrupts).get(id).copied().flatten() == Some(running) {
            return false;
        }
        self.drop_send_now(handle, id);
        true
    }

    /// The mark and what it was for go together: pressed again, it is for the turn running then.
    fn drop_send_now(&self, handle: &Arc<ChatDocHandle>, id: &str) {
        lock(&handle.interrupts).remove(id);
        let _ = handle.doc.set_queued_send_now(id, None);
        handle.publish_queue();
    }

    pub(crate) fn sends_once_files_land(&self, chat_id: &str, id: &str) -> bool {
        self.open_to_read(chat_id)
            .and_then(|handle| Ok(handle.doc.read_queue()?))
            .is_ok_and(|queue| {
                queue
                    .iter()
                    .any(|row| row.id == id && row.send_now.is_some())
            })
    }

    /// Runs during a live turn too, which the rest of the drain waits out: a
    /// row's files landing has to reach the devices showing it, and a row
    /// asked to go now goes then. Its caller holds the drain lock.
    async fn settle_awaited_files(&self, handle: &Arc<ChatDocHandle>) {
        let Ok(queue) = handle.doc.read_queue() else {
            return;
        };
        // A mark another device wrote into the chat is for the turn running as it arrives.
        let running = self.turn_running(&handle.chat_id);
        {
            let marked = |row: &&QueuedMessage| row.send_now == Some(QueueSendNow::Interrupt);
            let mut interrupts = lock(&handle.interrupts);
            interrupts.retain(|id, _| queue.iter().filter(marked).any(|row| row.id == *id));
            for row in queue.iter().filter(marked) {
                interrupts.entry(row.id.clone()).or_insert(running);
            }
        }
        let mut landed = Vec::new();
        for row in queue {
            let missing = self.missing_row_attachments(&row);
            if row.awaiting_files == missing.is_empty() {
                let _ = handle
                    .doc
                    .set_queued_awaiting_files(&row.id, !missing.is_empty());
                handle.publish_queue();
            }
            let Some(how) = row.send_now else {
                continue;
            };
            if how == QueueSendNow::Interrupt && self.interrupt_outlived(handle, &row.id) {
                continue;
            }
            if missing.is_empty() {
                landed.push((row.id, how));
                continue;
            }
            self.fetch_from_store(&handle.chat_id, &missing);
            if self.row_bytes_lost(&row, &missing) && self.fail_queued_row(handle, &row) {
                self.forget_store_looks(&missing);
                continue;
            }
            self.arm_attachment_wait(handle);
        }
        for (id, how) in landed {
            // Again: the row before this one may have begun a turn.
            if how == QueueSendNow::Interrupt && self.interrupt_outlived(handle, &id) {
                continue;
            }
            let sent = match how {
                QueueSendNow::Steer => self.steer_with_row(handle, &id).await,
                QueueSendNow::Interrupt => self.interrupt_with_row(handle, &id).await,
            };
            if let Err(err) = sent {
                tracing::warn!(chat = %handle.chat_id, row = %id, error = %err,
                    "a row sent now stays queued: it couldn't go once its files landed");
                self.drop_send_now(handle, &id);
            }
        }
    }

    pub async fn drain_queue(&self, handle: &Arc<ChatDocHandle>) {
        // What is sent to an outside client's chat waits in its queue: the client takes it (`TakeThreadMessages`).
        if zeron_proto::is_client_chat(&handle.chat_id) {
            return;
        }
        let Some(_dispatch) = self.dispatch_guard() else {
            return;
        };
        let Some(sessions) = self.sessions() else {
            return;
        };
        if !self.is_host(&handle.chat_id) {
            return;
        }
        let _drain = handle.drain_lock.lock().await;
        if self.moved_away(&handle.chat_id).is_some() {
            return;
        }
        self.settle_awaited_files(handle).await;
        if sessions
            .deferred_until(&handle.chat_id)
            .is_some_and(|at| at > now_ms())
        {
            return;
        }
        self.take_queued_goal_clears(&sessions, handle);
        self.queue_tandem_hop(&sessions, handle);
        self.thaw_recovered_queue(handle, &sessions);
        if handle.queue_paused.load(Ordering::Acquire) {
            return;
        }
        loop {
            let Ok(queue) = handle.doc.read_queue() else {
                return;
            };
            let Some(head) = queue.first().cloned() else {
                return;
            };
            match &head.delivery_gate {
                Some(QueueDeliveryGate::Editing {
                    lease_id,
                    owner_device_id,
                    expires_at_ms,
                    base_text_hash,
                    ..
                }) if *expires_at_ms <= now_ms() => {
                    let review = QueueDeliveryGate::ReviewRequired {
                        previous_lease_id: lease_id.clone(),
                        owner_device_id: owner_device_id.clone(),
                        since_ms: now_ms(),
                        base_text_hash: base_text_hash.clone(),
                    };
                    let _ = handle.doc.set_queued_delivery_gate(&head.id, Some(&review));
                    handle.publish_queue();
                    self.save_snapshot(handle);
                    return;
                }
                Some(QueueDeliveryGate::Editing {
                    lease_id,
                    expires_at_ms,
                    ..
                }) => {
                    self.arm_queue_edit_expiry(handle, &head.id, lease_id, *expires_at_ms);
                    return;
                }
                Some(QueueDeliveryGate::ReviewRequired { .. }) => return,
                None => {}
            }
            if handle.handback_held(&head.id) {
                return;
            }
            // In flight, not just Working: an agent parked on a question owns
            // the turn too, and the composer queues on the same reading. Taking
            // `AwaitingInput` for idle would send the follow-up as a fresh turn
            // and abandon the question.
            if sessions.turn_in_flight(&handle.chat_id) {
                return;
            }
            if sessions.holds_background_work(&handle.chat_id) {
                let effective_cfg = head.config.clone().or_else(|| {
                    self.workspace()
                        .and_then(|ws| ws.chat_config(&handle.chat_id))
                });
                if let Some(cfg) = effective_cfg
                    && sessions.config_requires_transport_restart(&handle.chat_id, cfg.harness, cfg.access)
                {
                    return;
                }
            }
            // A row from another device names its images by `pending://` ref
            // while the bytes chase it over the peer link. Hold it until they
            // land — UploadCommit re-drains — rather than handing the agent
            // refs it cannot open. The rows after it go meanwhile.
            let mut next = None;
            let mut failed = false;
            for (index, row) in queue.into_iter().enumerate() {
                let missing = self.missing_row_attachments(&row);
                if missing.is_empty() {
                    next = Some((index, row));
                    break;
                }
                self.fetch_from_store(&handle.chat_id, &missing);
                // Nothing on the way: the row fails, with a retry, rather than
                // wait for bytes that aren't coming.
                if self.row_bytes_lost(&row, &missing) && self.fail_queued_row(handle, &row) {
                    self.forget_store_looks(&missing);
                    failed = true;
                    break;
                }
                tracing::info!(chat = %handle.chat_id, row = %row.id,
                    "queued row held: attachment bytes in transit");
                self.arm_attachment_wait(handle);
            }
            if failed {
                continue;
            }
            let Some((index, head)) = next else {
                return;
            };
            if index > 0 && (head.delivery_gate.is_some() || handle.handback_held(&head.id)) {
                return;
            }
            let send = QueueSend::NextTurn;
            let Ok(Some(item)) = handle.doc.take_queued(&head.id) else {
                return;
            };
            lock(&handle.steered_rows).retain(|row| row != &item.id);
            handle.publish_queue();
            if let Err(err) = self.dispatch_queued(handle, &item, send).await {
                tracing::warn!(chat = %handle.chat_id, error = %err, "queued send failed");
                // A hand-off that could not start is not kept: left queued, a stale plan would run after the person's next message.
                if let Some(leg) = zeron_proto::tandem::leg_of(&item.id) {
                    sessions.tandem_stalled(
                        &handle.chat_id,
                        leg == zeron_proto::tandem::TandemLeg::Executor,
                    );
                    return;
                }
                handle.queue_paused.store(true, Ordering::Release);
                let _ = handle.doc.insert_queued(index, &item);
                handle.publish_queue();
                return;
            }
        }
    }

    async fn await_earlier_prompts(
        &self,
        sessions: &SessionsEngine,
        handle: &Arc<ChatDocHandle>,
        stop_id: &str,
    ) {
        let started = tokio::time::Instant::now();
        loop {
            let bound = if sessions.turn_in_flight(&handle.chat_id) {
                std::time::Duration::from_secs(2)
            } else {
                std::time::Duration::from_secs(15)
            };
            if started.elapsed() >= bound {
                return;
            }
            let Ok(commands) = handle.doc.read_commands() else {
                return;
            };
            let Some(at) = commands.iter().position(|c| c.id == stop_id) else {
                return;
            };
            let earlier_prompt = commands[..at].iter().any(|c| {
                c.status == SessionCommandStatus::Pending
                    && matches!(
                        c.payload,
                        SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
                    )
            });
            if !earlier_prompt {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    async fn await_earlier_controls(&self, handle: &Arc<ChatDocHandle>, prompt_id: &str) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        while tokio::time::Instant::now() < deadline {
            let Ok(commands) = handle.doc.read_commands() else {
                return;
            };
            let Some(at) = commands.iter().position(|c| c.id == prompt_id) else {
                return;
            };
            let earlier_control = {
                let executing = lock(&self.inner.executing);
                commands[..at].iter().any(|c| {
                    c.status == SessionCommandStatus::Pending
                        && !matches!(
                            c.payload,
                            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
                        )
                        && executing.contains(&c.id)
                })
            };
            if !earlier_control {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// Call under the drain lock.
    fn stop_children(&self, sessions: &SessionsEngine, chat_id: &str) -> bool {
        let children = self.children_to_stop(chat_id, sessions.stop_delegated(chat_id));
        for child in &children {
            crate::delegation::interrupt(self, child);
        }
        !children.is_empty()
    }

    /// The person's "Stop subagents" on a chat that waits on them.
    pub(crate) async fn stop_delegated(&self, chat_id: &str) -> Result<bool, EngineError> {
        let Some(sessions) = self.sessions() else {
            return Ok(false);
        };
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        Ok(self.stop_children(&sessions, chat_id))
    }

    /// Stop the active turn without treating the resulting Idle transition as
    /// permission to release the next queued message. The same lock used by
    /// drains closes the race between clicking Cancel and the status watcher.
    /// A plain Stop ends only the turn: background subagents, shells and the
    /// chats it delegated keep running and report back. A `teardown`
    /// (`cancel_task`) also ends those chats, here and on other devices, and
    /// a parked runtime still running background work, which the idle
    /// reaper spares.
    async fn interrupt_and_pause_queue(
        &self,
        sessions: &SessionsEngine,
        handle: &Arc<ChatDocHandle>,
        teardown: bool,
    ) -> Result<bool, EngineError> {
        let _drain = handle.drain_lock.lock().await;
        let delegated = teardown && self.stop_children(sessions, &handle.chat_id);
        if !sessions.turn_in_flight(&handle.chat_id)
            && !(teardown && sessions.holds_background_work(&handle.chat_id))
        {
            return Ok(delegated);
        }
        handle.queue_frozen_by_recovery.store(false, Ordering::Release);
        handle.queue_paused.store(true, Ordering::Release);
        self.cancel_held_sends(handle);
        sessions.cancel_agent_compact(&handle.chat_id);
        if sessions.drop_chat_move(&handle.chat_id, true).is_some()
            && self
                .workspace()
                .is_none_or(|ws| ws.set_chat_move(&handle.chat_id, None).is_ok())
            && let Err(err) = handle.write_system_note(
                &new_id(),
                zeron_proto::handoff::MOVE_STOPPED,
                None,
                now_ms(),
            )
        {
            tracing::warn!(chat = %handle.chat_id, error = %err, "move stopped note failed");
        }
        let stopped = if teardown {
            sessions.interrupt(&handle.chat_id).await
        } else {
            sessions.stop_turn(&handle.chat_id).await
        };
        match stopped {
            Ok(true) => Ok(true),
            Ok(false) => {
                handle.queue_paused.store(false, Ordering::Release);
                Ok(false)
            }
            Err(err) => {
                handle.queue_paused.store(false, Ordering::Release);
                Err(err)
            }
        }
    }

    /// Call under the drain lock. The turn a Tandem chat owes next (the plan
    /// to its executor, or the hand-back to its planner) becomes the queue's
    /// next row, under the divider that says who took over.
    fn queue_tandem_hop(&self, sessions: &SessionsEngine, handle: &Arc<ChatDocHandle>) {
        use zeron_proto::tandem::{self, TandemAgent, TandemLeg, TandemRecord};
        let chat_id = &handle.chat_id;
        if !sessions.tandem().owes(chat_id) || sessions.turn_in_flight(chat_id) {
            return;
        }
        let pair = self
            .workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .and_then(|chat| Some((chat.config.clone()?, chat.tandem()?.clone())));
        // Tandem was turned off while the pair worked.
        let Some((config, pair)) = pair else {
            sessions.tandem_stalled(chat_id, false);
            return;
        };
        let Some(hop) = sessions.tandem().take(chat_id) else {
            return;
        };
        // A message already waiting is the person's (or a wake): it goes first, to the planner.
        let waiting = handle.doc.read_queue().map_or(true, |queue| !queue.is_empty());
        if waiting && matches!(hop, crate::tandem::Hop::Run(_)) {
            sessions.tandem().gave_way(chat_id, &hop);
            return;
        }
        let (leg, why, text, replan_if, row_text) = match hop {
            crate::tandem::Hop::Run(plan) => (
                TandemLeg::Executor,
                Some(
                    if sessions.tandem().revised(chat_id) {
                        tandem::PLAN_REVISED
                    } else {
                        tandem::PLAN_READY
                    }
                    .to_owned(),
                ),
                plan.plan.trim().to_owned(),
                plan.replan_if.clone(),
                tandem::run_text(&plan.plan, plan.replan_if.as_deref()),
            ),
            crate::tandem::Hop::Back(back) => (
                TandemLeg::Planner,
                Some(back.why.clone().unwrap_or_else(|| tandem::PLAN_DONE.to_owned())),
                back.report.clone().unwrap_or_default(),
                None,
                tandem::back_text(back.why.as_deref(), back.report.as_deref()),
            ),
        };
        let record = TandemRecord {
            leg,
            planner: TandemAgent {
                harness: config.harness.as_str().to_owned(),
                model: config.model.clone(),
            },
            executor: TandemAgent {
                harness: pair.harness.as_str().to_owned(),
                model: pair.model.clone(),
            },
            why,
            text: Some(text).filter(|text| !text.is_empty()),
            replan_if,
            ..Default::default()
        };
        let now = now_ms();
        if let Err(err) = handle.write_tandem(&new_id(), &record, now) {
            tracing::warn!(chat = %chat_id, error = %err, "tandem divider write failed");
        }
        // The executor did hand back, so the transcript says so; the waiting message is the planner's next turn.
        if waiting {
            sessions.tandem().gave_way(chat_id, &crate::tandem::Hop::Back(Default::default()));
            return;
        }
        let row = QueuedMessage {
            config: None,
            id: tandem::row_id(leg, &new_id()),
            text: row_text,
            attachments: Vec::new(),
            hold_for_turn_end: false,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now,
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            from_chat_id: Some(chat_id.to_string()),
            computer_generation: Some(handle.doc.computer_generation()),
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
        };
        match handle.doc.push_queued(&row) {
            Ok(_) => handle.publish_queue(),
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "tandem hand-off not queued");
                sessions.tandem_stalled(chat_id, leg == TandemLeg::Executor);
            }
        }
    }

    /// The chat that runs `owner`'s plans when its executor does not share the owner's chat: one chat for every hand-off.
    pub(crate) fn tandem_child(&self, owner: &str, pair: &zeron_proto::ChatTandem) -> Option<String> {
        let device = pair.device.as_ref().unwrap_or(&self.inner.config.device_id);
        self.workspace()?
            .read_chats()
            .ok()?
            .into_iter()
            .filter(|chat| !chat.archived && chat.device_id == *device)
            .filter(|chat| {
                chat.delegation
                    .as_ref()
                    .is_some_and(|d| d.tandem && d.delegated_by_chat_id == owner)
            })
            .filter(|chat| {
                chat.config.as_ref().is_some_and(|config| {
                    config.harness == pair.harness && (pair.model.is_none() || config.model == pair.model)
                })
            })
            .max_by_key(|chat| chat.created_at)
            .map(|chat| chat.id)
    }

    /// The divider for a plan that went to the executor's own chat.
    pub(crate) fn tandem_handed(
        &self,
        chat_id: &str,
        child: &str,
        plan: &str,
        replan_if: Option<String>,
        started: bool,
    ) -> Result<(), EngineError> {
        use zeron_proto::tandem::{self, TandemAgent, TandemLeg, TandemRecord};
        let pair = self
            .workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .and_then(|chat| {
                let device = chat.tandem_device().map(str::to_owned);
                Some((chat.config.clone()?, chat.tandem()?.clone(), device, chat.branch))
            });
        let Some((config, pair, device, branch)) = pair else {
            return Err(EngineError::Other(tandem::MODE_OFF.into()));
        };
        let revised = self.sessions().is_some_and(|sessions| sessions.tandem().revised(chat_id));
        // The folder goes to another device once, with the chat that will work in it.
        let why = match branch.filter(|_| started && device.is_some()) {
            Some(branch) => format!("plan and branch {branch} sent"),
            None if revised => tandem::PLAN_REVISED.to_owned(),
            None => tandem::PLAN_READY.to_owned(),
        };
        let record = TandemRecord {
            leg: TandemLeg::Executor,
            planner: TandemAgent {
                harness: config.harness.as_str().to_owned(),
                model: config.model.clone(),
            },
            executor: TandemAgent {
                harness: pair.harness.as_str().to_owned(),
                model: pair.model.clone(),
            },
            why: Some(why),
            text: Some(plan.trim().to_owned()),
            replan_if,
            chat: Some(child.to_owned()),
            device,
            branch: None,
        };
        self.open(chat_id)?
            .write_tandem(&new_id(), &record, now_ms())
            .map_err(|err| EngineError::Other(err.to_string()))
    }

    /// The dividers for results coming back from Tandem executors in chats of their own.
    pub(crate) fn tandem_backs(
        &self,
        parent: &str,
        tasks: &[zeron_proto::DelegatedTask],
    ) -> Vec<zeron_proto::tandem::TandemRecord> {
        use zeron_proto::tandem::{self, TandemAgent, TandemLeg, TandemRecord};
        let Some(ws) = self.workspace() else {
            return Vec::new();
        };
        let Some(config) = ws.chat_config(parent) else {
            return Vec::new();
        };
        tasks
            .iter()
            .filter_map(|task| {
                let child = ws.chat(&task.child_chat_id).ok().flatten()?;
                child.delegation.as_ref().filter(|d| d.tandem)?;
                let why = match task.status {
                    zeron_proto::DelegatedStatus::Completed => tandem::PLAN_DONE,
                    zeron_proto::DelegatedStatus::Failed => "failed",
                    _ => "stopped",
                };
                Some(TandemRecord {
                    leg: TandemLeg::Planner,
                    planner: TandemAgent {
                        harness: config.harness.as_str().to_owned(),
                        model: config.model.clone(),
                    },
                    executor: TandemAgent {
                        harness: task.harness.as_str().to_owned(),
                        model: task.model.clone(),
                    },
                    why: Some(why.to_owned()),
                    text: task.result.clone().filter(|text| !text.trim().is_empty()),
                    replan_if: None,
                    chat: Some(task.child_chat_id.clone()),
                    device: (task.target_device_id != self.inner.config.device_id)
                        .then(|| task.target_device_id.clone()),
                    branch: task
                        .work
                        .as_ref()
                        .filter(|work| work.error.is_none())
                        .and_then(|work| work.branch.clone()),
                })
            })
            .collect()
    }

    fn cancel_held_sends(&self, handle: &Arc<ChatDocHandle>) {
        lock(&handle.held_sends).clear();
        lock(&handle.steered_rows).clear();
        for row in handle.doc.read_queue().unwrap_or_default() {
            if row.send_now.is_some() {
                self.drop_send_now(handle, &row.id);
            }
        }
        handle.publish_queue();
    }

    /// What the agent of `chat_id` reads for a message `from` another chat sent it.
    pub(crate) fn from_chat_prompt(&self, chat_id: &str, from: &str, prompt: String) -> String {
        let chat = |id: &str| self.workspace().and_then(|ws| ws.chat(id).ok().flatten());
        // The chat that delegated this one speaks as its user: agents treat a peer's words as optional.
        if from == chat_id || chat(chat_id).is_some_and(|me| me.delegated_by() == Some(from)) {
            return prompt;
        }
        let title = chat(from).and_then(|chat| chat.title);
        thread_message_prompt(from, title.as_deref(), &prompt)
    }

    /// Boxed here: this future holds a whole turn's start, and inlined it takes its callers to the end of a worker's stack.
    fn dispatch_queued<'a>(
        &'a self,
        handle: &'a Arc<ChatDocHandle>,
        item: &'a QueuedMessage,
        send: QueueSend,
    ) -> futures::future::BoxFuture<'a, Result<(), EngineError>> {
        Box::pin(self.send_queued(handle, item, send))
    }

    async fn send_queued(
        &self,
        handle: &Arc<ChatDocHandle>,
        item: &QueuedMessage,
        send: QueueSend,
    ) -> Result<(), EngineError> {
        let Some(sessions) = self.sessions() else {
            return Err(EngineError::Other("sessions engine not wired".into()));
        };
        // A relay no ledger holds was queued before a restart ended its agent.
        if item.engine_sent
            && zeron_proto::agent_messages::relayed(&item.text).is_some()
            && !sessions.relay_expected(&handle.chat_id, &item.id)
        {
            tracing::info!(chat = %handle.chat_id, row = %item.id, "relay from before a restart dropped");
            lock(&handle.steered_rows).retain(|row| row != &item.id);
            handle.publish_queue();
            return Ok(());
        }
        if typed_by_person(item)
            && self.take_goal_clear(&sessions, handle, Some(&item.id), &item.text, item.issued_at)
        {
            lock(&handle.held_sends).remove(&item.id);
            lock(&handle.steered_rows).retain(|row| row != &item.id);
            handle.publish_queue();
            return Ok(());
        }
        let chat_id = &handle.chat_id;
        let message_id = item.id.clone();
        sessions.uncancel_sent_message(chat_id, &message_id);
        let from_person = from_the_person(item);
        if !self.missing_row_attachments(item).is_empty() {
            return Err(EngineError::Other("its images are still uploading".into()));
        }
        if !from_person {
            sessions.tandem().zeron_row(chat_id, &message_id);
        }
        let computer_control = self.computer_control_for(
            &sessions,
            handle,
            &item.text,
            item.from_chat_id.as_deref(),
            item.computer_generation,
        );
        // d38 before any transcript write: a re-queued row must not already read as delivered.
        if send == QueueSend::Steer
            && self.computer_flip_waits(&sessions, chat_id, computer_control)
        {
            handle.doc.insert_queued(0, item)?;
            handle.publish_queue();
            return Ok(());
        }
        let note_turn = |opens: bool| {
            self.note_mission_turn(
                &sessions,
                chat_id,
                &message_id,
                &item.text,
                from_person,
                opens,
            );
        };
        let mut attachments = item.attachments.clone();
        let held = lock(&handle.held_sends).remove(&item.id);
        let mut prompt = if held.is_some() {
            item.text.clone()
        } else {
            queued_message_prompt(&item.text, &attachments)
        };
        self.resolve_attachment_refs(&mut prompt, &mut attachments);
        if let (Some(from), Some(request_id)) = (&item.from_chat_id, &item.input_request)
            && !self.awaits_input(&sessions, from, request_id)
        {
            return Ok(());
        }
        if let Some(from) = &item.from_chat_id {
            // The entry keeps the raw text with its provenance; only what the
            // harness sees carries the framing. Written first so the
            // dispatch's own idempotent write finds it.
            handle.write_user_message_from(
                &message_id,
                &prompt,
                item.issued_at.min(now_ms()),
                Some(from),
            )?;
            // A step handback names every step thread it reports on; one sender line would hide the rest.
            if item.input_request.is_none() && item.task_steps.is_empty() {
                prompt = self.from_chat_prompt(chat_id, from, prompt);
            }
        }
        if !item.delegated_tasks.is_empty() {
            handle.write_user_message_from(
                &message_id,
                &item.text,
                item.issued_at.min(now_ms()),
                item.delegated_tasks.first().map(String::as_str),
            )?;
        }
        if send == QueueSend::Steer
            && item
                .config
                .as_ref()
                .is_none_or(|cfg| sessions.live_run_matches_config(chat_id, cfg))
        {
            note_turn(!sessions.turn_in_flight(chat_id));
            let outcome = if from_person {
                sessions
                    .steer_now(
                        chat_id,
                        &prompt,
                        attachments.clone(),
                        Some(message_id.clone()),
                        Some(computer_control),
                        now_ms(),
                    )
                    .await?
            } else {
                sessions
                    .steer_at(
                        chat_id,
                        &prompt,
                        &attachments,
                        Some(message_id.clone()),
                        Some(computer_control),
                        now_ms(),
                    )
                    .await?
            };
            match outcome {
                SteerOutcome::Accepted => {
                    if item.engine_sent {
                        sessions.relay_taken(chat_id, &message_id);
                    }
                    if from_person {
                        self.offer_person_message_wake(chat_id, Some(&item.id), &item.text);
                    }
                    return Ok(());
                }
                SteerOutcome::NotSteerable
                    if self.computer_flip_waits(&sessions, chat_id, computer_control) =>
                {
                    handle.doc.insert_queued(0, item)?;
                    handle.publish_queue();
                    return Ok(());
                }
                SteerOutcome::DeferredByUpdate => {
                    return Err(EngineError::Other(
                        "agent update pending; the message remains queued".into(),
                    ));
                }
                SteerOutcome::WaitsForTurnEnd => {
                    if let Some(request) = held {
                        lock(&handle.held_sends).insert(item.id.clone(), request);
                    }
                    handle
                        .doc
                        .insert_queued(handle.steer_slot(&item.id)?, item)?;
                    handle.publish_queue();
                    return Ok(());
                }
                // The run died under us between the status read and the send;
                // fall through and start a fresh turn with it.
                SteerOutcome::NotSteerable => {}
            }
        }
        // Same reading of "busy" as the drain: a turn parked on a question is
        // still a turn, and it has to be stopped before this one starts.
        // The message replaces the turn, not the agent: its background work
        // keeps running.
        if send == QueueSend::Interrupt && sessions.turn_in_flight(chat_id) {
            sessions.stop_turn(chat_id).await?;
        }
        note_turn(true);
        let previous = sessions.last_request(chat_id);
        let request = held.or_else(|| {
            self.request_from_chat_row(chat_id, &prompt)
                .map(|mut current| {
                    if let Some(previous) = &previous {
                        current.auto_approve = previous.auto_approve;
                        current.worktree = previous.worktree.clone();
                    }
                    current
                })
                .or(previous)
        });
        let Some(mut request) = request else {
            return Err(EngineError::Other(
                "no live run and no prior run config".into(),
            ));
        };
        if let Some(cfg) = &item.config {
            request.harness = Some(cfg.harness);
            request.model = cfg.model.clone();
            request.reasoning = cfg.reasoning;
            request.model_options = cfg.model_options.clone();
        }
        request.prompt = prompt;
        request.resume = None;
        request.attachments = attachments;
        request.computer_control = computer_control;
        let harness = self.harness_for_request(chat_id, &request);
        if item.config.is_some() {
            // A row queued for another provider: its seam lands above it, as
            // a send's does (the fresh-run path here marks none).
            sessions.note_provider_switch(chat_id, harness, handle, Some(&message_id));
        }
        if item.engine_sent {
            sessions.relay_taken(chat_id, &message_id);
        }
        if let Err(err) = self
            .dispatch_with_source_context(&sessions, chat_id, harness, request, Some(message_id))
            .await
        {
            sessions.relay_untaken(chat_id, &item.id);
            return Err(err);
        }
        if let Some(cfg) = &item.config
            && let Some(ws) = self.workspace()
        {
            let mut updated = ws.chat_config(chat_id).unwrap_or_else(|| cfg.clone());
            updated.harness = cfg.harness;
            updated.model = cfg.model.clone();
            updated.reasoning = cfg.reasoning;
            updated.model_options = cfg.model_options.clone();
            if let Err(err) = ws.set_chat_config(chat_id, &updated) {
                tracing::warn!(chat = %chat_id, error = %err, "queued row chat config update failed");
            }
        }
        if from_person {
            self.offer_person_message_wake(chat_id, Some(&item.id), &item.text);
        }
        Ok(())
    }

    fn nudge_remote_host(&self, chat_id: &str) {
        if self.inner.config.edge.is_none() || self.remote_host_for(chat_id).is_none() {
            return;
        }
        if let Err(err) = self.inner.store.schedule_sync_job(chat_id, "remote-wake") {
            tracing::warn!(chat = %chat_id, %err, "remote host wake persistence failed");
        }
    }

    fn remote_host_for(&self, chat_id: &str) -> Option<String> {
        let workspace = self.workspace()?;
        let host_device = match workspace.chat(chat_id) {
            Ok(Some(chat)) => chat.device_id,
            _ => return None,
        };
        (host_device != self.inner.config.device_id).then_some(host_device)
    }

    fn spawn_command_delivery(
        &self,
        chat_id: &str,
        entry: SessionCommandEntry,
        transfers: Vec<crate::uploads::AttachmentTransfer>,
    ) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let host = self.clone();
        let chat = chat_id.to_string();
        self.spawn_worker_on(&runtime, async move {
            let Some(target) = host.remote_host_for(&chat) else {
                return;
            };
            if !transfers.is_empty() && !host.deliver_attachments(&chat, &transfers).await {
                return;
            }
            let mut wake = zeron_sync::wake::subscribe();
            let mut online = zeron_sync::wake::subscribe_online();
            let give_up = tokio::time::Instant::now() + RELAY_GIVE_UP;
            let grace_end = tokio::time::Instant::now() + ROWS_GRACE;
            while tokio::time::Instant::now() < grace_end {
                if host.rows_flushed(&chat) {
                    return;
                }
                tokio::time::sleep(ROWS_POLL).await;
            }
            let mut backoff = RELAY_BACKOFF_BASE;
            loop {
                if host.rows_flushed(&chat) {
                    return;
                }
                match host.relay_command(&target, &chat, &entry).await {
                    Ok(outcome) => {
                        tracing::info!(chat = %chat, device = %target, command = %entry.id,
                            outcome, "command delivered via peer relay");
                        return;
                    }
                    Err(err) => {
                        tracing::warn!(chat = %chat, device = %target, error = %err,
                            backoff_ms = backoff.as_millis() as u64,
                            "peer-relay delivery retrying");
                    }
                }
                if tokio::time::Instant::now() >= give_up {
                    tracing::warn!(chat = %chat, command = %entry.id,
                        "peer-relay delivery gave up; command remains queued in the doc");
                    return;
                }
                while wake.try_recv().is_ok() {}
                while online.try_recv().is_ok() {}
                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {}
                    _ = wake.recv() => {}
                    _ = online.recv() => {}
                }
                backoff = (backoff * 2).min(RELAY_BACKOFF_CAP);
            }
        });
    }

    async fn deliver_attachments(
        &self,
        chat: &str,
        transfers: &[crate::uploads::AttachmentTransfer],
    ) -> bool {
        let mut wake = zeron_sync::wake::subscribe();
        let mut online = zeron_sync::wake::subscribe_online();
        let mut backoff = TRANSFER_BACKOFF_BASE;
        let deadline = tokio::time::Instant::now() + ATTACHMENT_WAIT_MAX;
        let mut delivered = HashSet::new();
        loop {
            let Some(target) = self.remote_host_for(chat) else {
                return true;
            };
            match self.push_attachments(&target, transfers, &mut delivered).await {
                Ok(()) => {
                    tracing::info!(chat = %chat, device = %target,
                        count = transfers.len(), "queued attachments delivered");
                    self.nudge_remote_host(chat);
                    return true;
                }
                Err(TransferError::Permanent(err)) => {
                    tracing::warn!(chat = %chat, device = %target, error = %err,
                        "queued attachment transfer failed permanently");
                    return false;
                }
                Err(TransferError::Transient(err)) => {
                    tracing::warn!(chat = %chat, device = %target, error = %err,
                        backoff_ms = backoff.as_millis() as u64,
                        "queued attachment transfer retrying");
                }
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(chat = %chat, "queued attachment transfer gave up (wait cap)");
                return false;
            }
            while wake.try_recv().is_ok() {}
            while online.try_recv().is_ok() {}
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = wake.recv() => {}
                _ = online.recv() => {}
            }
            backoff = (backoff * 2).min(TRANSFER_BACKOFF_CAP);
        }
    }

    fn rows_flushed(&self, chat_id: &str) -> bool {
        let handle = lock(&self.inner.handles).get(chat_id).cloned();
        handle
            .and_then(|h| lock(&h.chat2).as_ref().map(|c| c.stats()))
            .is_some_and(|s| s.connected && s.pending_pushes == 0)
    }

    async fn relay_command(
        &self,
        target: &str,
        chat_id: &str,
        entry: &SessionCommandEntry,
    ) -> Result<&'static str, String> {
        let supported = self
            .workspace()
            .and_then(|ws| ws.read_devices().ok())
            .into_iter()
            .flatten()
            .find(|d| d.id == target)
            .and_then(|d| d.version.as_deref().and_then(zeron_proto::version_triple))
            .is_some_and(|v| v >= RELAY_MIN_VERSION);
        if !supported {
            return Err("host does not support relay delivery (version gate)".into());
        }
        let links = self
            .inner
            .links
            .get()
            .ok_or_else(|| "peer links not wired".to_string())?;
        let client = links
            .client(target)
            .await
            .map_err(|e| format!("peer link: {e}"))?;
        let params = serde_json::json!({ "chatId": chat_id, "entry": entry });
        let call = client.call(zeron_rpc::methods::RELAY_COMMAND, params);
        match tokio::time::timeout(RELAY_CALL_TIMEOUT, call).await {
            Err(_) => {
                links.invalidate(target);
                Err("relay call timed out; peer link suspect".into())
            }
            Ok(Err(zeron_rpc::RpcError::Failed(err))) => Err(format!("host refused: {err}")),
            Ok(Err(err)) => {
                links.invalidate(target);
                Err(format!("relay call failed: {err}"))
            }
            Ok(Ok(reply)) => Ok(match reply.get("outcome").and_then(|v| v.as_str()) {
                Some("executed") => "executed",
                Some("duplicate") => "duplicate",
                Some("expired") => "expired",
                Some("superseded") => "superseded",
                _ => "accepted",
            }),
        }
    }

    pub fn retry_delivery(&self, chat_id: &str) -> Result<(), EngineError> {
        self.retry_delivery_within(chat_id, 0)
    }

    pub fn restart_waiting_clocks(&self, chat_id: &str) -> Result<(), EngineError> {
        let known = self
            .workspace()
            .and_then(|w| w.chat(chat_id).ok().flatten())
            .is_some();
        if !known {
            return Ok(());
        }
        self.retry_delivery_within(chat_id, WAKE_BOOT_MARGIN_MS)
    }

    fn retry_delivery_within(&self, chat_id: &str, ending_within: i64) -> Result<(), EngineError> {
        let handle = self.open(chat_id)?;
        if let Some(chat2) = lock(&handle.chat2).as_ref() {
            chat2.redial();
        }
        let held_messages = self.held_message_ids(chat_id);
        if held_messages.is_empty() {
            self.nudge_remote_host(chat_id);
        }
        self.retry_held_sends(chat_id)?;
        let peer_transfers = self.peer_transfers_needed(chat_id);
        let commands = handle.doc.read_commands()?;
        let ends_by = now_ms() + ending_within;
        let ending = |c: &SessionCommandEntry| {
            c.status == SessionCommandStatus::Pending && c.effective_expiry() <= ends_by
        };
        let pending: Vec<SessionCommandEntry> = commands
            .iter()
            .filter(|c| {
                c.status == SessionCommandStatus::Pending
                    && !ending(c)
                    && !self.inner.store.is_processed(&c.id).unwrap_or(false)
            })
            .cloned()
            .collect();
        for entry in pending {
            let transfers = if peer_transfers {
                command_transfers(&entry)
            } else {
                Vec::new()
            };
            self.spawn_command_delivery(chat_id, entry, transfers);
        }
        let messages = handle.doc.read_entries_shared().unwrap_or_default();
        let message_landed = |mid: &str| messages.iter().any(|m| m.id == mid);
        let mut latest_dead: HashMap<String, &SessionCommandEntry> = HashMap::new();
        for c in &commands {
            let Some(mid) = (match &c.payload {
                SessionCommandPayload::Run { message_id, .. } => Some(message_id.as_str()),
                SessionCommandPayload::Steer { message_id, .. } => message_id.as_deref(),
                _ => None,
            }) else {
                continue;
            };
            if message_landed(mid) || held_messages.iter().any(|held| held == mid) {
                continue;
            }
            let dead = match c.status {
                SessionCommandStatus::Rejected | SessionCommandStatus::Expired => true,
                SessionCommandStatus::Pending if ending(c) => {
                    !lock(&self.inner.executing).contains(&c.id)
                }
                SessionCommandStatus::Pending => {
                    self.inner.store.is_processed(&c.id).unwrap_or(false)
                        && !lock(&self.inner.executing).contains(&c.id)
                }
                _ => false,
            };
            if !dead {
                continue;
            }
            let live_attempt = commands.iter().any(|o| {
                o.id != c.id
                    && o.status == SessionCommandStatus::Pending
                    && !ending(o)
                    && !self.inner.store.is_processed(&o.id).unwrap_or(false)
                    && match (&o.payload, &c.payload) {
                        (
                            SessionCommandPayload::Run { message_id: a, .. },
                            SessionCommandPayload::Run { message_id: b, .. },
                        ) => a == b,
                        (
                            SessionCommandPayload::Steer { message_id: a, .. },
                            SessionCommandPayload::Steer { message_id: b, .. },
                        ) => a == b,
                        _ => false,
                    }
            });
            if live_attempt {
                continue;
            }
            match latest_dead.entry(mid.to_string()) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    if c.issued_at > slot.get().issued_at {
                        slot.insert(c);
                    }
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(c);
                }
            }
        }
        for old in latest_dead.values() {
            if old.status == SessionCommandStatus::Pending {
                let why = if ending(old) {
                    "its time ran out while it waited — superseded by retry"
                } else {
                    "interrupted before completion — superseded by retry"
                };
                self.resolve_command(&handle, &old.id, SessionCommandStatus::Rejected, Some(why));
            }
            let now = now_ms();
            let reissue = SessionCommandEntry {
                id: new_id(),
                payload: old.payload.clone(),
                issued_by: self.inner.config.device_id.clone(),
                issued_at: now,
                based_on: messages.last().map(|m| CommandBasedOn {
                    turn_id: Some(m.id.clone()),
                    frontier: None,
                }),
                expires_at: Some(now + self.command_ttl(chat_id)),
                status: SessionCommandStatus::Pending,
                resolution: None,
                computer_generation: old.computer_generation,
            };
            tracing::info!(chat = %chat_id, old = %old.id, new = %reissue.id,
                "retry re-issues a dead send attempt");
            let transfers = command_transfers(&reissue);
            if self.hold_reissue(chat_id, &reissue, &transfers)? {
                continue;
            }
            handle.doc.queue_command(&reissue)?;
            self.spawn_command_delivery(chat_id, reissue, transfers);
        }
        if tokio::runtime::Handle::try_current().is_ok() {
            let host = self.clone();
            let handle = handle.clone();
            self.spawn_worker(async move { host.drain_commands(&handle).await });
        }
        Ok(())
    }

    pub async fn ingest_relayed_command(
        &self,
        chat_id: &str,
        entry: SessionCommandEntry,
    ) -> Result<&'static str, EngineError> {
        let handle = self.open(chat_id)?;
        let missing = self.missing_attachments(&entry);
        if !missing.is_empty() {
            self.fetch_from_store(chat_id, &missing);
            return Err(EngineError::Other("attachments not landed yet".into()));
        }
        let sessions = self
            .sessions()
            .ok_or_else(|| EngineError::Other("executor unavailable".into()))?;
        let _prompt_guard = if matches!(
            entry.payload,
            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
        ) {
            Some(handle.command_drain_lock.lock().await)
        } else {
            None
        };
        let commands = handle.doc.read_commands()?;
        let messages = handle.doc.read_entries_shared().unwrap_or_default();
        let current_turn_id = messages.last().map(|m| m.id.clone());
        let turn_is_past = |turn_id: &str| messages.iter().any(|m| m.id == turn_id);
        let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(false);
        let disposition = evaluate_command(
            &entry,
            &EvaluationContext {
                is_processed: &is_processed,
                now_ms: now_ms(),
                entries: &commands,
                current_turn_id: current_turn_id.as_deref(),
                turn_is_past: &turn_is_past,
            },
        );
        if matches!(disposition, CommandDisposition::Skip) {
            return Ok("duplicate");
        }
        if !lock(&self.inner.executing).insert(entry.id.clone()) {
            return Ok("duplicate");
        }
        let marked = self.inner.store.mark_processed(&entry.id);
        let result = match marked {
            Err(err) => Err(err.into()),
            Ok(false) => Ok("duplicate"),
            Ok(true) => match disposition {
                CommandDisposition::Skip => Ok("duplicate"),
                CommandDisposition::Expired => Ok("expired"),
                CommandDisposition::Superseded => Ok("superseded"),
                CommandDisposition::Execute => match {
                    if _prompt_guard.is_some() {
                        self.await_earlier_controls(&handle, &entry.id).await;
                    }
                    self.execute(&sessions, &handle, &entry).await
                } {
                    Ok(_) => Ok("executed"),
                    Err(err) => Err(err),
                },
            },
        };
        lock(&self.inner.executing).remove(&entry.id);
        result
    }

    async fn push_attachments(
        &self,
        target: &str,
        transfers: &[crate::uploads::AttachmentTransfer],
        delivered: &mut HashSet<String>,
    ) -> Result<(), TransferError> {
        use TransferError::{Permanent, Transient};
        let Some(links) = self.inner.links.get() else {
            return Err(Permanent("peer links not wired".into()));
        };
        let Some(uploads) = self.inner.uploads.get() else {
            return Err(Permanent("uploads not wired".into()));
        };
        let client = links
            .client(target)
            .await
            .map_err(|e| Transient(format!("peer link: {e}")))?;
        let call = |method: &'static str, params: serde_json::Value| {
            let client = &client;
            async move {
                match links.call_direct(target, method, &params).await {
                    Some(answer) => answer,
                    None => client.call(method, params).await,
                }
            }
        };
        for transfer in transfers {
            if delivered.contains(&transfer.upload_id) {
                continue;
            }
            let source = uploads.pending_target(&transfer.upload_id, &transfer.file_name);
            let bytes = tokio::fs::read(&source)
                .await
                .map_err(|e| Permanent(format!("staged attachment missing: {e}")))?;
            let total = bytes.len() as u64;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let reached = |to: Option<(u64, i64)>| {
                let mut reached = lock(&self.inner.push_reached);
                match to {
                    Some(to) => reached.insert(transfer.upload_id.clone(), to),
                    None => reached.remove(&transfer.upload_id),
                };
            };
            let (mut seq, mut last_sent) = lock(&self.inner.push_reached)
                .get(&transfer.upload_id)
                .copied()
                .filter(|(_, sent)| zeron_rpc::upload_acks_fresh(*sent, now_ms()))
                .unwrap_or((0, now_ms()));
            let resumed = seq > 0;
            let start_of = |seq: u64| (seq as usize * TRANSFER_CHUNK_B64).min(b64.len());
            let progress = |seq: u64| {
                let done = ((start_of(seq) as u64) * 3 / 4).min(total);
                self.transfer_progress_set(&transfer.upload_id, &transfer.file_name, done, total);
            };
            progress(seq);
            let _progress = TransferProgressGuard {
                host: self,
                upload_id: &transfer.upload_id,
            };
            // This device may sleep between two slices, past the host's staging: an older host commits what is left.
            let still_staged = |last_sent: i64| {
                if zeron_rpc::upload_acks_fresh(last_sent, now_ms()) {
                    Ok(())
                } else {
                    Err(Transient(
                        "the host may have dropped the first chunks".into(),
                    ))
                }
            };
            let count = b64.len().div_ceil(TRANSFER_CHUNK_B64).max(1) as u64;
            let push = |seq: u64| {
                let params = serde_json::json!({
                    "uploadId": transfer.upload_id, "seq": seq,
                    "data": &b64[start_of(seq)..start_of(seq + 1)],
                });
                let call = call(zeron_rpc::methods::UPLOAD_CHUNK, params);
                async move { (now_ms(), tokio::time::timeout(TRANSFER_CHUNK_TIMEOUT, call).await) }
            };
            some_at_once(seq..count, push, |(sent, reply)| {
                match reply {
                    Err(_) => {
                        links.invalidate(target);
                        return Err(Transient("chunk push timed out; peer link suspect".into()));
                    }
                    Ok(Err(zeron_rpc::RpcError::Failed(err))) => {
                        return Err(Permanent(format!("host refused chunk: {err}")));
                    }
                    Ok(Err(err)) => {
                        links.invalidate(target);
                        return Err(Transient(format!("chunk push failed: {err}")));
                    }
                    Ok(Ok(_)) => {}
                }
                still_staged(last_sent)?;
                last_sent = sent;
                seq += 1;
                progress(seq);
                reached(Some((seq, last_sent)));
                Ok(())
            })
            .await?;
            still_staged(last_sent)?;
            let params = serde_json::json!({
                "uploadId": transfer.upload_id, "fileName": transfer.file_name,
                "chunks": seq, "bytes": total,
            });
            let call = call(zeron_rpc::methods::UPLOAD_COMMIT, params);
            match tokio::time::timeout(TRANSFER_COMMIT_TIMEOUT, call).await {
                Err(_) => {
                    links.invalidate(target);
                    return Err(Transient("commit timed out; peer link suspect".into()));
                }
                Ok(Err(zeron_rpc::RpcError::Failed(err))) => {
                    reached(None);
                    // An older host no longer has what an earlier try sent, perhaps because that try's
                    // commit went through and only its answer was lost. All of it again settles both.
                    if resumed {
                        return Err(Transient(format!("host refused a resumed commit: {err}")));
                    }
                    return Err(Permanent(format!("host refused commit: {err}")));
                }
                Ok(Err(err)) => {
                    links.invalidate(target);
                    return Err(Transient(format!("commit failed: {err}")));
                }
                Ok(Ok(reply)) => {
                    reached(None);
                    if reply["missing"].is_array() {
                        return Err(Transient("the host lost some of the chunks".into()));
                    }
                    delivered.insert(transfer.upload_id.clone());
                }
            }
        }
        Ok(())
    }

    pub fn upload_tool_sidecar(&self, chat_id: &str, payload: zeron_doc::SidecarPayload) {
        self.enqueue_tool_sidecar(chat_id, payload, false);
    }

    pub fn upload_tool_sidecar_durable(&self, chat_id: &str, payload: zeron_doc::SidecarPayload) {
        self.enqueue_tool_sidecar(chat_id, payload, true);
    }

    fn enqueue_tool_sidecar(
        &self,
        chat_id: &str,
        payload: zeron_doc::SidecarPayload,
        durable: bool,
    ) {
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        // Saved before it is sent, so the edge never holds more of a subagent than this disk.
        let transcript = lock(&self.inner.handles).get(&payload.part_id).cloned();
        if let Some(handle) = transcript {
            self.save_snapshot(&handle);
        }
        let mut items: Vec<(String, String, &'static str, Vec<u8>)> = Vec::new();
        if let Some(output) = payload.output {
            items.push((
                format!("{chat_id}/{}", payload.part_id),
                payload.part_id.clone(),
                "text/plain; charset=utf-8",
                output.into_bytes(),
            ));
        }
        if let Some(diff) = &payload.diff
            && let Ok(json) = serde_json::to_vec(diff)
        {
            let diff_part = format!("{}.diff", payload.part_id);
            items.push((
                format!("{chat_id}/{diff_part}"),
                diff_part,
                "application/json",
                json,
            ));
        }
        for (blob_key, part_id, content_type, raw_body) in items {
            let Some((body, is_tombstone)) =
                bound_sidecar_body(&part_id, content_type, raw_body, durable)
            else {
                continue;
            };
            let rev = match self.inner.store.next_sidecar_rev(
                &blob_key,
                chat_id,
                &part_id,
                content_type,
                durable.then_some(body.as_slice()),
            ) {
                Ok(rev) => rev,
                Err(err) => {
                    tracing::warn!(blob_key, error = %err, "failed to persist sidecar revision");
                    continue;
                }
            };
            let url = format!(
                "{}/blob/{}/{}",
                edge.url.trim_end_matches('/'),
                chat_id,
                encode_part_segment(&part_id)
            );
            self.enqueue_sidecar_item(
                blob_key,
                QueuedSidecarUpload {
                    url,
                    part_id,
                    content_type: content_type.to_owned(),
                    rev,
                    body,
                    durable,
                    is_tombstone,
                },
            );
        }
    }

    fn resume_pending_sidecar_corrections(&self) {
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        let pending = match self.inner.store.list_pending_sidecar_corrections() {
            Ok(rows) if !rows.is_empty() => rows,
            Ok(_) => return,
            Err(err) => {
                tracing::warn!(error = %err, "failed to load pending sidecar corrections");
                return;
            }
        };
        for row in pending {
            let Some((body, is_tombstone)) =
                bound_sidecar_body(&row.part_id, &row.content_type, row.body, true)
            else {
                continue;
            };
            let url = format!(
                "{}/blob/{}/{}",
                edge.url.trim_end_matches('/'),
                row.chat_id,
                encode_part_segment(&row.part_id)
            );
            self.enqueue_sidecar_item(
                row.blob_key,
                QueuedSidecarUpload {
                    url,
                    part_id: row.part_id,
                    content_type: row.content_type,
                    rev: row.rev,
                    body,
                    durable: true,
                    is_tombstone,
                },
            );
        }
    }

    fn enqueue_sidecar_item(&self, blob_key: String, item: QueuedSidecarUpload) {
        let Some(edge) = self.inner.config.edge.clone() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (should_spawn, wake) = {
            let mut queues = lock(&self.inner.sidecar_queue);
            let slot = queues.entry(blob_key.clone()).or_default();
            let replace = slot.pending.as_ref().is_none_or(|cur| {
                if cur.durable && !item.durable {
                    false
                } else {
                    item.rev > cur.rev || (item.rev == cur.rev && item.durable)
                }
            });
            if replace {
                slot.pending = Some(item);
            }
            let wake = slot.wake.clone();
            if slot.running {
                (false, wake)
            } else {
                slot.running = true;
                (true, wake)
            }
        };
        wake.notify_one();
        if !should_spawn {
            return;
        }
        let inner = self.inner.clone();
        self.spawn_worker_on(&runtime, async move {
            enum UploadResult {
                Acked,
                RetryTransient,
                RetryWithTombstone,
                TerminalDrop,
            }

            let mut current: Option<QueuedSidecarUpload> = None;
            let mut backoff = std::time::Duration::from_millis(100);
            loop {
                let mut next = {
                    let mut queues = lock(&inner.sidecar_queue);
                    let newer = queues.get_mut(&blob_key).and_then(|slot| {
                        let take = match (&current, &slot.pending) {
                            (Some(cur), Some(pend)) => {
                                pend.rev > cur.rev && (!cur.durable || pend.durable)
                            }
                            (None, Some(_)) => true,
                            _ => false,
                        };
                        if take { slot.pending.take() } else { None }
                    });
                    if let Some(item) = newer {
                        backoff = std::time::Duration::from_millis(100);
                        item
                    } else if let Some(retry) = current.take() {
                        retry
                    } else {
                        if let Some(slot) = queues.get_mut(&blob_key) {
                            slot.running = false;
                            if slot.pending.is_none() {
                                queues.remove(&blob_key);
                            }
                        }
                        break;
                    }
                };

                let outcome = match edge.bearer().await {
                    Ok(bearer) => {
                        let sent = inner
                            .http
                            .put(&next.url)
                            .bearer_auth(&bearer)
                            .header("content-type", &next.content_type)
                            .header("x-zeron-blob-rev", next.rev.to_string())
                            .body(next.body.clone())
                            .send()
                            .await;
                        match sent {
                            Ok(res) if res.status().is_success() => UploadResult::Acked,
                            Ok(res) if res.status() == reqwest::StatusCode::CONFLICT => {
                                let verified_superseded = match res.json::<serde_json::Value>().await
                                {
                                    Ok(val) => {
                                        val.get("stale").and_then(serde_json::Value::as_bool)
                                            == Some(true)
                                            && val
                                                .get("currentRev")
                                                .and_then(serde_json::Value::as_str)
                                                .and_then(|s| s.parse::<u64>().ok())
                                                .is_some_and(|cur| cur >= next.rev)
                                    }
                                    Err(_) => false,
                                };
                                if verified_superseded {
                                    UploadResult::Acked
                                } else {
                                    tracing::warn!(
                                        url = %next.url,
                                        rev = next.rev,
                                        durable = next.durable,
                                        "tool sidecar upload returned unverified 409; retrying"
                                    );
                                    UploadResult::RetryTransient
                                }
                            }
                            Ok(res) if res.status() == reqwest::StatusCode::PAYLOAD_TOO_LARGE => {
                                if next.durable && !next.is_tombstone {
                                    tracing::warn!(
                                        url = %next.url,
                                        rev = next.rev,
                                        "tool sidecar upload rejected 413; falling back to bounded tombstone"
                                    );
                                    UploadResult::RetryWithTombstone
                                } else {
                                    tracing::error!(
                                        url = %next.url,
                                        rev = next.rev,
                                        durable = next.durable,
                                        "tool sidecar upload permanently rejected with 413; dropping"
                                    );
                                    UploadResult::TerminalDrop
                                }
                            }
                            Ok(res)
                                if res.status().is_client_error()
                                    && !matches!(
                                        res.status(),
                                        reqwest::StatusCode::UNAUTHORIZED
                                            | reqwest::StatusCode::FORBIDDEN
                                            | reqwest::StatusCode::REQUEST_TIMEOUT
                                            | reqwest::StatusCode::TOO_MANY_REQUESTS
                                    ) =>
                            {
                                tracing::error!(
                                    url = %next.url,
                                    rev = next.rev,
                                    status = res.status().as_u16(),
                                    durable = next.durable,
                                    "tool sidecar upload permanently rejected; dropping"
                                );
                                UploadResult::TerminalDrop
                            }
                            Ok(res) => {
                                tracing::warn!(
                                    url = %next.url,
                                    rev = next.rev,
                                    status = res.status().as_u16(),
                                    durable = next.durable,
                                    "tool sidecar upload rejected transiently"
                                );
                                UploadResult::RetryTransient
                            }
                            Err(err) => {
                                let err = describe_http_error(err);
                                tracing::warn!(
                                    url = %next.url,
                                    rev = next.rev,
                                    error = %err,
                                    durable = next.durable,
                                    "tool sidecar upload failed"
                                );
                                UploadResult::RetryTransient
                            }
                        }
                    }
                    Err(_) => UploadResult::RetryTransient,
                };

                match outcome {
                    UploadResult::Acked | UploadResult::TerminalDrop => {
                        if next.durable {
                            let _ = inner.store.ack_sidecar_correction(&blob_key, next.rev);
                        }
                        backoff = std::time::Duration::from_millis(100);
                        continue;
                    }
                    UploadResult::RetryWithTombstone => {
                        next.body = sidecar_tombstone_body(&next.part_id, &next.content_type);
                        next.is_tombstone = true;
                        current = Some(next);
                        continue;
                    }
                    UploadResult::RetryTransient => {
                        if !next.durable {
                            continue;
                        }
                    }
                }
                current = Some(next);
                tokio::select! {
                    biased;
                    _ = inner.shutdown.cancelled() => {
                        let mut queues = lock(&inner.sidecar_queue);
                        if let Some(slot) = queues.get_mut(&blob_key) {
                            slot.running = false;
                            if slot.pending.is_none() {
                                queues.remove(&blob_key);
                            }
                        }
                        break;
                    }
                    _ = wake.notified() => {}
                    _ = tokio::time::sleep(backoff) => {
                        backoff = (backoff * 2).min(std::time::Duration::from_secs(30));
                    }
                }
            }
        });
    }

    pub async fn fetch_tool_blob(&self, blob_ref: &str) -> Result<String, EngineError> {
        let valid = blob_ref.split_once('/').is_some_and(|(chat, part)| {
            !chat.is_empty()
                && chat.len() <= 128
                && chat
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && !part.is_empty()
                && part.len() <= 200
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:#~-".contains(&b))
        });
        if !valid {
            return Err(EngineError::Other(format!("bad blob ref: {blob_ref}")));
        }
        let Some(edge) = self.inner.config.edge.clone() else {
            return Err(EngineError::Other("offline: no edge configured".into()));
        };
        let bearer = edge.bearer().await?;
        let (chat, part) = blob_ref.split_once('/').expect("validated above");
        let url = format!(
            "{}/blob/{}/{}",
            edge.url.trim_end_matches('/'),
            chat,
            encode_part_segment(part)
        );
        let res = self
            .inner
            .http
            .get(&url)
            .bearer_auth(&bearer)
            .send()
            .await
            .map_err(|e| {
                EngineError::Other(format!("sidecar fetch failed: {}", describe_http_error(e)))
            })?;
        if !res.status().is_success() {
            return Err(EngineError::Other(format!(
                "sidecar fetch: HTTP {}",
                res.status().as_u16()
            )));
        }
        res.text().await.map_err(|e| {
            EngineError::Other(format!(
                "sidecar body read failed: {}",
                describe_http_error(e)
            ))
        })
    }

    /// §2.2 writer discipline: we host a chat iff its workspace row's `deviceId` is
    /// ours; a chat with no row is claimable (claim-on-first-command). Without a
    /// wired workspace host (bare-DocHost tests) every open chat is ours — M2's
    /// behavior, now the degenerate case.
    fn work_is_off_for(&self, chat_id: &str) -> bool {
        let opened_by_a_chat = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
            .is_some_and(|chat| chat.created_by_chat_id.is_some() && !chat.is_person_opened());
        opened_by_a_chat
            && self
                .inner
                .repos
                .get()
                .is_some_and(|repos| !crate::work::accepts(repos.data_dir()))
    }

    pub(crate) fn moved_away(&self, chat_id: &str) -> Option<String> {
        let chat = self.workspace()?.chat(chat_id).ok()??;
        zeron_proto::handoff::move_closes(&chat).map(zeron_proto::handoff::move_refusal)
    }

    pub(crate) async fn close_for_move(
        &self,
        chat_id: &str,
        moving: &zeron_proto::ChatMove,
    ) -> Result<(), EngineError> {
        let handle = self.open(chat_id)?;
        let _drain = handle.drain_lock.lock().await;
        if let Some(why) = self.moved_away(chat_id) {
            return Err(EngineError::Other(why));
        }
        if self
            .sessions()
            .is_some_and(|sessions| sessions.turn_in_flight(chat_id))
            || !handle.doc.read_queue()?.is_empty()
        {
            return Err(EngineError::Other(
                "A message is waiting in this chat. Let it run or remove it, then move the chat."
                    .into(),
            ));
        }
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("This device has no workspace yet.".into()))?;
        workspace.set_chat_move(chat_id, Some(moving))?;
        Ok(())
    }

    pub(crate) fn is_host(&self, chat_id: &str) -> bool {
        self.workspace().is_none_or(|ws| ws.is_host(chat_id))
    }

    /// Unlike `is_host`, false for a chat the registry has no row for. A
    /// sub-agent's transcript goes with its chat.
    fn hosted_here(&self, doc_id: &str) -> bool {
        let chat_id = doc_id
            .split_once("--sub--")
            .map_or(doc_id, |(chat, _)| chat);
        self.workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .is_some_and(|chat| chat.device_id == self.inner.config.device_id)
    }

    /// Whether this device's copy of the chat holds all the relay has, once
    /// opened and synced for at most `within`.
    pub async fn caught_up_within(
        &self,
        chat_id: &str,
        within: std::time::Duration,
    ) -> Result<bool, EngineError> {
        let (host, id) = (self.clone(), chat_id.to_owned());
        let handle = tokio::task::spawn_blocking(move || host.open_to_read(&id))
            .await
            .map_err(|e| EngineError::Other(e.to_string()))??;
        if self.inner.config.edge.is_none() || self.is_host(chat_id) {
            return Ok(true);
        }
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if lock(&handle.chat2).as_ref().is_some_and(|c| c.caught_up()) {
                return Ok(true);
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    pub(crate) fn harness_for(&self, chat_id: &str) -> HarnessId {
        self.workspace()
            .and_then(|ws| ws.chat_config(chat_id))
            .map(|config| config.harness)
            .unwrap_or(self.inner.config.default_harness)
    }

    pub(crate) fn harness_for_request(
        &self,
        chat_id: &str,
        request: &zeron_proto::RunRequest,
    ) -> HarnessId {
        request.harness.unwrap_or_else(|| self.harness_for(chat_id))
    }

    pub async fn drain_commands(&self, handle: &Arc<ChatDocHandle>) {
        self.drain_command_kind(handle, false).await;
    }

    async fn drain_command_kind(&self, handle: &Arc<ChatDocHandle>, controls_only: bool) {
        let _dispatch = if controls_only {
            None
        } else {
            match self.dispatch_guard() {
                Some(guard) => Some(guard),
                None => return,
            }
        };
        let Some(sessions) = self.sessions() else {
            return;
        };
        if !self.is_host(&handle.chat_id) {
            return;
        }
        let mut prompt_guard = if controls_only {
            None
        } else {
            handle.command_drain_lock.try_lock().ok()
        };
        let mut skipped: HashSet<String> = HashSet::new();
        loop {
            let commands = match handle.doc.read_commands() {
                Ok(commands) => commands,
                Err(err) => {
                    tracing::warn!(chat = %handle.chat_id, error = %err, "command read failed");
                    return;
                }
            };
            let is_processed = |id: &str| self.inner.store.is_processed(id).unwrap_or(false);
            let still_pending = |id: &str| {
                handle.doc.read_commands().is_ok_and(|now| {
                    now.iter()
                        .any(|c| c.id == id && c.status == SessionCommandStatus::Pending)
                })
            };
            for c in &commands {
                if c.status == SessionCommandStatus::Pending
                    && !skipped.contains(&c.id)
                    && is_processed(&c.id)
                    && !lock(&self.inner.executing).contains(&c.id)
                    && still_pending(&c.id)
                {
                    tracing::warn!(chat = %handle.chat_id, command = %c.id,
                        "command consumed but never resolved (crash mid-execute?); rejecting");
                    self.resolve_command(
                        handle,
                        &c.id,
                        SessionCommandStatus::Rejected,
                        Some("interrupted before completion — retry to send again"),
                    );
                    skipped.insert(c.id.clone());
                }
            }
            let Some(entry) = commands
                .iter()
                .find(|c| {
                    c.status == SessionCommandStatus::Pending
                        && !skipped.contains(&c.id)
                        && !is_processed(&c.id)
                        && (!matches!(
                            c.payload,
                            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
                        ) || prompt_guard.is_some())
                })
                .cloned()
            else {
                if prompt_guard.is_none() && !controls_only {
                    prompt_guard = Some(handle.command_drain_lock.lock().await);
                    continue;
                }
                return;
            };
            let messages = handle.doc.read_entries_shared().unwrap_or_default();
            let current_turn_id = messages.last().map(|m| m.id.clone());
            // A Stop names the last message its sender saw. The turn it is
            // aimed at is over only once a prompt sent after it has landed:
            // the turn's own reply and the sends its device queued ahead of
            // the Stop (it cancels those) land after that message too, and
            // reading them as a new turn dropped the Stop. Another device's
            // prompt is a turn the sender may never have seen.
            let covered = sends_before(&commands, &entry);
            let turn_is_past = |turn_id: &str| {
                messages
                    .iter()
                    .position(|m| m.id == turn_id)
                    .is_some_and(|at| {
                        messages[at + 1..]
                            .iter()
                            .any(|m| m.role == MessageRole::User && !covered.contains(&m.id))
                    })
            };
            let disposition = evaluate_command(
                &entry,
                &EvaluationContext {
                    is_processed: &is_processed,
                    now_ms: now_ms(),
                    entries: &commands,
                    current_turn_id: current_turn_id.as_deref(),
                    turn_is_past: &turn_is_past,
                },
            );
            // Queued-attachment gate (BEFORE the processed mark — a deferred
            // command must stay eligible): a Run/Steer naming `pending://`
            // refs whose bytes haven't landed on this device yet waits for
            // the transfer instead of running without its images. The wait is
            // bounded unless they're safely stored; past it the command fails
            // loudly. Nothing waits behind it: a later message goes at once,
            // and this one lands when its files do.
            if matches!(disposition, CommandDisposition::Execute) {
                let missing = self.missing_attachments(&entry);
                if !missing.is_empty() {
                    self.fetch_from_store(&handle.chat_id, &missing);
                    if now_ms().saturating_sub(entry.issued_at) < ATTACHMENT_WAIT_MAX_MS
                        || self.bytes_on_their_way(&missing)
                    {
                        tracing::info!(chat = %handle.chat_id, command = %entry.id,
                            missing = missing.len(), "command deferred: attachment bytes in transit");
                        self.arm_attachment_wait(handle);
                        skipped.insert(entry.id.clone());
                        continue;
                    }
                    if !lock(&self.inner.executing).insert(entry.id.clone()) {
                        skipped.insert(entry.id.clone());
                        continue;
                    }
                    if let Err(err) = self.inner.store.mark_processed(&entry.id) {
                        tracing::error!(chat = %handle.chat_id, error = %err,
                            "processed-ledger write failed; halting drain");
                        lock(&self.inner.executing).remove(&entry.id);
                        return;
                    }
                    tracing::warn!(chat = %handle.chat_id, command = %entry.id,
                        "command rejected: attachments never arrived");
                    self.forget_store_looks(&missing);
                    self.resolve_command(
                        handle,
                        &entry.id,
                        SessionCommandStatus::Rejected,
                        Some("attachments never arrived"),
                    );
                    lock(&self.inner.executing).remove(&entry.id);
                    continue;
                }
            }
            if !lock(&self.inner.executing).insert(entry.id.clone()) {
                skipped.insert(entry.id.clone());
                continue;
            }
            if let Err(err) = self.inner.store.mark_processed(&entry.id) {
                tracing::error!(chat = %handle.chat_id, error = %err, "processed-ledger write failed; halting drain");
                lock(&self.inner.executing).remove(&entry.id);
                return;
            }
            match disposition {
                CommandDisposition::Skip => {
                    skipped.insert(entry.id.clone());
                }
                CommandDisposition::Expired => {
                    self.resolve_command(handle, &entry.id, SessionCommandStatus::Expired, None);
                }
                CommandDisposition::Superseded => {
                    self.resolve_command(handle, &entry.id, SessionCommandStatus::Superseded, None);
                }
                CommandDisposition::Execute => {
                    if matches!(
                        entry.payload,
                        SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
                    ) {
                        crate::wake_trace::mark_command(entry.issued_at);
                        tracing::debug!(target: "first_word", chat = %handle.chat_id, "drain picked the run");
                        self.await_earlier_controls(handle, &entry.id).await;
                    }
                    let (status, resolution) = match self.execute(&sessions, handle, &entry).await {
                        Ok(outcome) => outcome,
                        Err(err) => (SessionCommandStatus::Rejected, Some(err.to_string())),
                    };
                    self.resolve_command(handle, &entry.id, status, resolution.as_deref());
                }
            }
            lock(&self.inner.executing).remove(&entry.id);
        }
    }

    fn missing_attachments(&self, entry: &SessionCommandEntry) -> Vec<String> {
        let refs: Vec<String> = match &entry.payload {
            SessionCommandPayload::Run { request, .. } => request
                .attachments
                .iter()
                .filter(|p| crate::uploads::is_pending_ref(p))
                .cloned()
                .collect(),
            SessionCommandPayload::Steer { prompt, .. } => crate::uploads::pending_refs_in(prompt),
            _ => Vec::new(),
        };
        if refs.is_empty() {
            return refs;
        }
        let Some(uploads) = self.inner.uploads.get() else {
            return Vec::new();
        };
        refs.into_iter()
            .filter(|r| uploads.resolve_pending(r).is_none())
            .collect()
    }

    fn arm_attachment_wait(&self, handle: &Arc<ChatDocHandle>) {
        let chat = handle.chat_id.clone();
        if !lock(&self.inner.drain_waiting).insert(chat.clone()) {
            return;
        }
        let weak = Arc::downgrade(handle);
        let host = self.clone();
        self.spawn_worker(async move {
            loop {
                tokio::time::sleep(ATTACHMENT_WAIT_RECHECK).await;
                let Some(handle) = weak.upgrade() else { break };
                if !host.awaiting_attachments(&handle) {
                    break;
                }
                host.drain_commands(&handle).await;
                host.drain_queue(&handle).await;
                let Some(handle) = weak.upgrade() else { break };
                if !host.awaiting_attachments(&handle) {
                    break;
                }
            }
            lock(&host.inner.drain_waiting).remove(&chat);
        });
    }

    fn awaiting_attachments(&self, handle: &Arc<ChatDocHandle>) -> bool {
        let commands = handle.doc.read_commands().unwrap_or_default();
        let command_waiting = commands.iter().any(|c| {
            c.status == SessionCommandStatus::Pending
                && !self.inner.store.is_processed(&c.id).unwrap_or(false)
                && !self.missing_attachments(c).is_empty()
        });
        command_waiting
            || handle.doc.read_queue().is_ok_and(|queue| {
                queue
                    .iter()
                    .any(|row| !self.missing_row_attachments(row).is_empty())
            })
    }

    fn resolve_request_attachments(&self, request: &mut zeron_proto::RunRequest) {
        self.resolve_attachment_refs(&mut request.prompt, &mut request.attachments);
    }

    fn resolve_attachment_refs(&self, prompt: &mut String, attachments: &mut [String]) {
        let Some(uploads) = self.inner.uploads.get() else {
            return;
        };
        for path in attachments.iter_mut() {
            if let Some(abs) = uploads.localize(path) {
                *prompt = crate::uploads::rewrite_pending_ref(prompt, path, &abs);
                *path = abs;
            }
        }
        for path in crate::uploads::attachment_lines_in(&prompt.clone()) {
            if let Some(abs) = uploads.localize(&path) {
                *prompt = crate::uploads::rewrite_pending_ref(prompt, &path, &abs);
            }
        }
    }

    fn missing_row_attachments(&self, item: &QueuedMessage) -> Vec<String> {
        let Some(uploads) = self.inner.uploads.get() else {
            return Vec::new();
        };
        let mut refs: Vec<String> = item
            .attachments
            .iter()
            .filter(|p| crate::uploads::is_pending_ref(p))
            .cloned()
            .collect();
        for r in crate::uploads::pending_refs_in(&item.text) {
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
        refs.into_iter()
            .filter(|r| uploads.resolve_pending(r).is_none())
            .collect()
    }

    fn resolve_prompt_attachments(&self, prompt: &str) -> String {
        let Some(uploads) = self.inner.uploads.get() else {
            return prompt.to_string();
        };
        let mut out = prompt.to_string();
        let mut refs = crate::uploads::pending_refs_in(prompt);
        for path in crate::uploads::attachment_lines_in(prompt) {
            if !refs.contains(&path) {
                refs.push(path);
            }
        }
        for r in refs {
            if let Some(abs) = uploads.localize(&r) {
                out = crate::uploads::rewrite_pending_ref(&out, &r, &abs);
            }
        }
        out
    }

    fn resolve_command(
        &self,
        handle: &ChatDocHandle,
        command_id: &str,
        status: SessionCommandStatus,
        resolution: Option<&str>,
    ) {
        if let Err(err) = handle
            .doc
            .set_command_status(command_id, status, resolution)
        {
            tracing::warn!(
                chat = %handle.chat_id,
                command = %command_id,
                error = %err,
                "command outcome write failed"
            );
        }
    }

    fn cancelled_by_stop(
        &self,
        handle: &Arc<ChatDocHandle>,
        entry: &SessionCommandEntry,
    ) -> Option<String> {
        let message_id = match &entry.payload {
            SessionCommandPayload::Run { message_id, .. } => message_id.clone(),
            SessionCommandPayload::Steer { message_id, .. } => {
                message_id.clone().unwrap_or_else(|| entry.id.clone())
            }
            _ => return None,
        };
        let stop = lock(&handle.stopped_by).clone()?;
        let commands = handle.doc.read_commands().ok()?;
        let at = commands.iter().position(|c| c.id == entry.id)?;
        let stop_at = commands.iter().position(|c| c.id == stop)?;
        (at < stop_at).then_some(message_id)
    }

    async fn execute(
        &self,
        sessions: &SessionsEngine,
        handle: &Arc<ChatDocHandle>,
        entry: &SessionCommandEntry,
    ) -> Result<(SessionCommandStatus, Option<String>), EngineError> {
        let chat_id = &handle.chat_id;
        if let Some(message_id) = self.cancelled_by_stop(handle, entry) {
            let (prompt, attachments) = match &entry.payload {
                SessionCommandPayload::Run { request, .. } => {
                    (request.prompt.clone(), request.attachments.clone())
                }
                SessionCommandPayload::Steer { prompt, .. } => (prompt.clone(), Vec::new()),
                _ => (String::new(), Vec::new()),
            };
            let row = QueuedMessage {
                from_chat_id: None,
                computer_generation: None,
                delegated_tasks: Vec::new(),
                task_steps: Vec::new(),
                input_request: None,
                engine_sent: false,
                id: message_id,
                text: prompt,
                attachments,
                hold_for_turn_end: false,
                issued_by: entry.issued_by.clone(),
                issued_at: entry.issued_at.min(now_ms()),
                edited_at: None,
                delivery_gate: None,
                send_now: None,
                awaiting_files: false,
                config: None,
            };
            let queued = handle.doc.read_queue().is_ok_and(|q| q.iter().any(|r| r.id == row.id));
            if !queued && let Err(err) = handle.doc.insert_queued(0, &row) {
                tracing::warn!(chat = %chat_id, error = %err, "message cancelled by a Stop not kept in the queue");
            }
            handle.queue_paused.store(true, Ordering::Release);
            handle.publish_queue();
            tracing::info!(chat = %chat_id, "prompt sent before a Stop that has acted: held in the queue");
            return Ok((
                SessionCommandStatus::Applied,
                Some("cancelled by the Stop sent after it".into()),
            ));
        }
        if matches!(
            entry.payload,
            SessionCommandPayload::Run { .. } | SessionCommandPayload::Steer { .. }
        ) && let Some(why) = self.moved_away(chat_id)
        {
            return Ok((SessionCommandStatus::Rejected, Some(why)));
        }
        if matches!(entry.payload, SessionCommandPayload::Run { .. })
            && entry.issued_by != self.device_id()
            && self.work_is_off_for(chat_id)
        {
            return Ok((
                SessionCommandStatus::Rejected,
                Some("This device isn't accepting work from other devices.".into()),
            ));
        }
        match &entry.payload {
            SessionCommandPayload::Run {
                request,
                message_id,
            } => {
                if self.take_goal_clear(
                    sessions,
                    handle,
                    Some(message_id.as_str()),
                    &request.prompt,
                    entry.issued_at,
                ) {
                    return Ok((SessionCommandStatus::Applied, Some("goal cleared".into())));
                }
                let mut request = request.clone();
                request.mcp = None;
                request.extra_mcp.clear();
                request.env.clear();
                request.system_instructions = None;
                request.disable_native_subagents = false;
                request.code_mode = false;
                request.zeron_mcp_only = false;
                request.computer_control = self.computer_control_for(
                    sessions,
                    handle,
                    &request.prompt,
                    None,
                    entry.computer_generation,
                );
                if request.attachments.is_empty()
                    && request.worktree.is_none()
                    && self.computer_flip_waits(sessions, chat_id, request.computer_control)
                {
                    self.hold_for_turn_end(
                        chat_id,
                        &request.prompt,
                        Some(message_id),
                        entry.computer_generation,
                    )?;
                    return Ok((
                        SessionCommandStatus::Applied,
                        Some("held until the turn ends".into()),
                    ));
                }
                // Queued-attachment refs (`pending://`) resolve to this
                // host's absolute paths before anything persists or
                // dispatches — the drain already gated on the bytes being
                // present, so every ref resolves here.
                self.resolve_request_attachments(&mut request);
                let worktree_spec = request.worktree.take();
                let fresh_worktree = match &worktree_spec {
                    Some(spec) => {
                        let (cwd, fresh) = self.materialize_worktree(chat_id, &spec).await?;
                        request.cwd = cwd;
                        fresh
                    }
                    None => None,
                };
                if let Some(ws) = self.workspace() {
                    ws.claim_chat(chat_id, Some(&request.cwd))?;
                    if zeron_proto::projectless::is_home_cwd(&request.cwd)
                        && let Ok(Some(chat)) = ws.chat(chat_id)
                        && let Some(cwd) = chat.cwd.filter(|cwd| {
                            chat.space_id.is_none() && zeron_proto::projectless::is_scratch_cwd(cwd)
                        })
                    {
                        request.cwd = cwd;
                    }
                    if let Some(wt) = &fresh_worktree {
                        if let Err(err) = ws.set_chat_cwd(chat_id, &wt.path) {
                            tracing::warn!(chat = %chat_id, error = %err, "worktree cwd stamp failed");
                        }
                        if let Err(err) = ws.set_chat_branch(chat_id, &wt.branch) {
                            tracing::warn!(chat = %chat_id, error = %err, "worktree branch stamp failed");
                        }
                    }
                }
                if let Some(spec) = worktree_spec.as_ref()
                    && spec.space_id.is_some()
                {
                    self.complete_worktree_setup_handoff(
                        &entry.id,
                        chat_id,
                        spec,
                        fresh_worktree.as_ref(),
                    );
                }
                let harness = self.harness_for_request(chat_id, &request);
                let chat_config = self.workspace().and_then(|ws| ws.chat_config(chat_id));
                if let Some(config) = &chat_config {
                    request.inherit_chat_config(harness, config);
                }
                if let Some(ws) = self.workspace()
                    && chat_config.is_none()
                {
                    let config = zeron_proto::ChatConfig {
                        harness,
                        model: request.model.clone(),
                        reasoning: request.reasoning,
                        unrecognized_reasoning: None,
                        unrecognized_sandbox: None,
                        model_options: request.model_options.clone(),
                        sandbox: request.sandbox,
                        instructions: String::new(),
                        profile_id: None,
                        instance_id: None,
                        disabled_tools: request.disabled_tools.clone(),
                        access: request.access,
                        plan: request.plan,
                        mission: None,
                        tandem: None,
                    };
                    if let Err(err) = ws.set_chat_config(chat_id, &config) {
                        tracing::warn!(chat = %chat_id, error = %err, "run-config backfill failed");
                    }
                }
                let other_provider = sessions.live_harness(chat_id).is_some_and(|live| live != harness);
                let sent_before_turn = sessions
                    .turn_started_ms(chat_id)
                    .is_some_and(|started| entry.issued_at < started)
                    && self.live_turn_sent_earlier(handle, entry, message_id);
                if other_provider
                    || sent_before_turn
                    || sessions.transport_restart_blocked_by_busy(chat_id, harness, &request)
                    || sessions.defers_to_turn_end(chat_id, Some((harness, &request)))
                {
                    self.hold_until_turn_end(
                        handle,
                        message_id,
                        &request.prompt,
                        entry.issued_at,
                        false,
                        entry.computer_generation,
                        Some(&request),
                    )?;
                    return Ok((
                        SessionCommandStatus::Applied,
                        Some("held until the turn ends".into()),
                    ));
                }
                // Timestamp canonicalization: the user message lands in
                // history at the moment the user SENT it (the entry's
                // issued_at, clamped against clock skew) — not whenever this
                // host got around to draining a queued command. Idempotent by
                // id, so the dispatch path's own execution-time write dedupes
                // to a no-op. A provider switch's seam lands with it, above.
                let opens =
                    !sessions.turn_in_flight(chat_id) || !sessions.live_run_steerable(chat_id);
                self.note_mission_turn(sessions, chat_id, message_id, &request.prompt, true, opens);
                sessions.note_provider_switch(chat_id, harness, handle, Some(message_id));
                if let Err(err) = handle.write_user_message(
                    message_id,
                    &request.prompt,
                    entry.issued_at.min(now_ms()),
                ) {
                    tracing::warn!(chat = %chat_id, error = %err, "canonical user-message write failed");
                }
                let prompt = request.prompt.clone();
                self.dispatch_with_source_context(
                    sessions,
                    chat_id,
                    harness,
                    request,
                    Some(message_id.clone()),
                )
                .await?;
                self.offer_person_message_wake(chat_id, Some(message_id), &prompt);
                // A fresh user-authored turn is the deliberate action that
                // thaws a queue frozen by Cancel. Clear only after dispatch
                // succeeds so a failed send cannot silently unfreeze it.
                handle.queue_paused.store(false, Ordering::Release);
                Ok((SessionCommandStatus::Applied, None))
            }
            SessionCommandPayload::Steer { prompt, message_id } => {
                self.deliver_prompt(
                    sessions,
                    handle,
                    prompt,
                    message_id.clone(),
                    entry.issued_at,
                    entry.computer_generation,
                )
                .await
            }
            SessionCommandPayload::Interrupt { teardown } => {
                self.await_earlier_prompts(sessions, handle, &entry.id)
                    .await;
                *lock(&handle.stopped_by) = Some(entry.id.clone());
                if let Ok(commands) = handle.doc.read_commands()
                    && let Some(at) = commands.iter().position(|c| c.id == entry.id)
                {
                    let earlier = commands[..at]
                        .iter()
                        .filter(|c| c.status == SessionCommandStatus::Pending)
                        .filter_map(|c| match &c.payload {
                            SessionCommandPayload::Run { message_id, .. } => {
                                Some(message_id.clone())
                            }
                            SessionCommandPayload::Steer { message_id, .. } => {
                                Some(message_id.clone().unwrap_or_else(|| c.id.clone()))
                            }
                            _ => None,
                        })
                        .collect();
                    sessions.cancel_sent_messages(&handle.chat_id, earlier);
                }
                if let Some(computer) = sessions.computer() {
                    computer.stop_chat(chat_id, handle.doc.computer_generation());
                }
                // (Only a lead on another device stops a chat for good this way.)
                if *teardown {
                    self.note_cancelled(chat_id)?;
                }
                self.interrupt_and_pause_queue(sessions, handle, *teardown)
                    .await?;
                if *teardown {
                    let host = self.clone();
                    self.spawn_worker(async move {
                        host.settle_delegations(None).await;
                    });
                }
                Ok((SessionCommandStatus::Applied, None))
            }
            SessionCommandPayload::RespondInput {
                request_id,
                answers,
            } => {
                self.note_merge_answer(chat_id, request_id, answers);
                let change = sessions.change_request_to_send(chat_id, request_id, answers);
                if sessions.respond_input(chat_id, request_id, answers.clone())? {
                    if let Some(change) = change {
                        self.queue_message_after_turn(chat_id, &change, Vec::new())?;
                    }
                    return Ok((SessionCommandStatus::Applied, None));
                }
                let questions = handle.doc.read_entries_shared().ok().and_then(|entries| {
                    entries
                        .iter()
                        .rev()
                        .filter(|e| e.status != Some(MessageStatus::Streaming))
                        .find_map(|e| {
                            e.parts.iter().find_map(|p| match p {
                                MessagePart::Input {
                                    request_id: rid,
                                    questions,
                                    resolved: false,
                                    ..
                                } if rid == request_id => Some(questions.clone()),
                                _ => None,
                            })
                        })
                });
                let Some(questions) = questions else {
                    // An `ask_user` that stopped waiting, answered while its turn still runs.
                    if let Some(questions) = sessions.answer_lapsed(chat_id, request_id, answers) {
                        if answers.is_empty() {
                            return Ok((
                                SessionCommandStatus::Applied,
                                Some("closed unanswered".into()),
                            ));
                        }
                        let prompt = respond_input_prompt(&questions, answers);
                        self.hold_for_turn_end(chat_id, &prompt, None, entry.computer_generation)?;
                        return Ok((
                            SessionCommandStatus::Applied,
                            Some("held until the turn ends".into()),
                        ));
                    }
                    return Ok((
                        SessionCommandStatus::Rejected,
                        Some("no pending input request".into()),
                    ));
                };
                if questions.iter().any(UserInputQuestion::is_secret) {
                    return Ok((
                        SessionCommandStatus::Rejected,
                        Some("a secret is entered in its own card on the Mac".into()),
                    ));
                }
                // Consent binds only the turn that asked; a new turn must ask again.
                if questions.iter().any(UserInputQuestion::is_computer) {
                    if let Err(err) = handle.doc.resolve_input(request_id, None, now_ms()) {
                        tracing::warn!(chat = %chat_id, request = %request_id, error = %err,
                            "expired consent resolve failed");
                    }
                    return Ok((
                        SessionCommandStatus::Rejected,
                        Some("the turn that asked for Computer consent has ended".into()),
                    ));
                }
                // Closed without an answer: there is nothing to deliver, and
                // a resumed turn would only say so. Record it and stop.
                if answers.is_empty() {
                    handle.doc.resolve_input(request_id, Some(answers), now_ms())?;
                    return Ok((
                        SessionCommandStatus::Applied,
                        Some("closed unanswered".into()),
                    ));
                }
                let request = sessions
                    .last_request(chat_id)
                    .or_else(|| self.request_from_chat_row(chat_id, ""));
                let Some(mut request) = request else {
                    return Ok((
                        SessionCommandStatus::Rejected,
                        Some("no pending input request and no prior run config".into()),
                    ));
                };
                request.prompt = respond_input_prompt(&questions, answers);
                request.resume = None;
                request.attachments = Vec::new();
                request.computer_control = self.computer_control_for(
                    sessions,
                    handle,
                    &request.prompt,
                    None,
                    entry.computer_generation,
                );
                if let Err(err) = handle
                    .doc
                    .resolve_input(request_id, Some(answers), now_ms())
                {
                    tracing::warn!(chat = %chat_id, request = %request_id, error = %err,
                        "orphaned input resolve failed");
                }
                if self.computer_flip_waits(sessions, chat_id, request.computer_control) {
                    self.hold_for_turn_end(
                        chat_id,
                        &request.prompt,
                        None,
                        entry.computer_generation,
                    )?;
                    return Ok((
                        SessionCommandStatus::Applied,
                        Some("held until the turn ends".into()),
                    ));
                }
                let answer_id = new_id();
                handle.write_input_answer(&answer_id, &request.prompt, now_ms(), request_id)?;
                let harness = self.harness_for_request(chat_id, &request);
                self.dispatch_with_source_context(
                    sessions,
                    chat_id,
                    harness,
                    request,
                    Some(answer_id),
                )
                .await?;
                Ok((
                    SessionCommandStatus::Applied,
                    Some("answered as new turn".into()),
                ))
            }
        }
    }

    fn live_turn_sent_earlier(
        &self,
        handle: &Arc<ChatDocHandle>,
        entry: &SessionCommandEntry,
        message_id: &str,
    ) -> bool {
        let Some(live) = handle.doc.read_entries_shared().ok().and_then(|entries| {
            entries
                .iter()
                .rev()
                .find(|e| e.role == MessageRole::User)
                .map(|e| e.id.clone())
        }) else {
            return false;
        };
        if live == message_id {
            return false;
        }
        handle.doc.read_commands().is_ok_and(|commands| {
            commands.iter().any(|c| {
                c.id != entry.id
                    && c.issued_at <= entry.issued_at
                    && matches!(&c.payload, SessionCommandPayload::Run { message_id, .. } if *message_id == live)
            })
        })
    }

    fn hold_until_turn_end(
        &self,
        handle: &Arc<ChatDocHandle>,
        message_id: &str,
        prompt: &str,
        issued_at: i64,
        steer: bool,
        computer_generation: Option<u64>,
        request: Option<&zeron_proto::RunRequest>,
    ) -> Result<(), EngineError> {
        let item = QueuedMessage {
            id: message_id.to_string(),
            text: prompt.to_string(),
            attachments: request.map(|r| r.attachments.clone()).unwrap_or_default(),
            hold_for_turn_end: false,
            from_chat_id: None,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: issued_at.min(now_ms()),
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            computer_generation,
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
            config: None,
        };
        if handle.doc.read_queue()?.iter().any(|row| row.id == item.id) {
            return Ok(());
        }
        if let Some(request) = request {
            lock(&handle.held_sends).insert(item.id.clone(), request.clone());
        }
        if steer {
            handle
                .doc
                .insert_queued(handle.steer_slot(&item.id)?, &item)?;
        } else {
            handle.doc.push_queued(&item)?;
        }
        handle.queue_paused.store(false, Ordering::Release);
        handle.publish_queue();
        Ok(())
    }

    /// Claude Code holds a `/goal clear` sent mid-loop until the loop ends, so the turn is stopped as Stop does.
    pub async fn clear_goal(
        &self,
        sessions: &SessionsEngine,
        chat_id: &str,
    ) -> Result<GoalClear, EngineError> {
        if sessions.goal(chat_id).is_none() {
            return Ok(GoalClear::NoGoal);
        }
        let running = sessions.turn_in_flight(chat_id);
        if running {
            self.queue_command_aimed(
                chat_id,
                SessionCommandPayload::Interrupt { teardown: false },
                Vec::new(),
                false,
            )?;
            let deadline = tokio::time::Instant::now() + GOAL_STOP_SETTLE;
            while sessions.turn_in_flight(chat_id) && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            if sessions.turn_in_flight(chat_id) {
                tracing::warn!(chat = %chat_id, "the goal's turn did not stop: the goal stays");
                return Ok(GoalClear::TurnKept);
            }
        }
        Ok(match sessions.finish_goal_clear(chat_id, running) {
            true => GoalClear::Cleared,
            false => GoalClear::NoGoal,
        })
    }

    fn take_queued_goal_clears(&self, sessions: &SessionsEngine, handle: &Arc<ChatDocHandle>) {
        let Ok(queue) = handle.doc.read_queue() else {
            return;
        };
        let mut taken = 0;
        for (index, row) in queue.into_iter().enumerate() {
            if row.delivery_gate.is_some()
                || !typed_by_person(&row)
                || !sessions.running_goal_clear(&handle.chat_id, &row.text)
            {
                continue;
            }
            let Ok(Some(item)) = handle.doc.take_queued(&row.id) else {
                continue;
            };
            if self.take_goal_clear(sessions, handle, Some(&item.id), &item.text, item.issued_at) {
                lock(&handle.held_sends).remove(&item.id);
                lock(&handle.steered_rows).retain(|row| row != &item.id);
                taken += 1;
            } else {
                let _ = handle.doc.insert_queued(index - taken, &item);
            }
            handle.publish_queue();
        }
    }

    fn take_goal_clear(
        &self,
        sessions: &SessionsEngine,
        handle: &Arc<ChatDocHandle>,
        message_id: Option<&str>,
        prompt: &str,
        issued_at: i64,
    ) -> bool {
        if !sessions.running_goal_clear(&handle.chat_id, prompt) {
            return false;
        }
        if let Some(message_id) = message_id
            && let Err(err) = handle.write_user_message(message_id, prompt, issued_at.min(now_ms()))
        {
            tracing::warn!(chat = %handle.chat_id, error = %err, "typed goal clear's message write failed");
        }
        let host = self.clone();
        let sessions = sessions.clone();
        let chat = handle.chat_id.clone();
        tokio::spawn(async move {
            match host.clear_goal(&sessions, &chat).await {
                Ok(GoalClear::TurnKept) => {
                    sessions.write_system_note(&chat, "Goal not cleared: the turn did not stop.", None)
                }
                Ok(_) => {}
                Err(err) => tracing::warn!(chat = %chat, error = %err, "goal clear failed"),
            }
        });
        true
    }

    /// Put a typed prompt in front of a live agent: steer it in, or — with no
    /// live steerable run — deliver the durable command as the next turn.
    /// After an engine restart `last_request` is empty too, so rebuild the run
    /// config from the chat's workspace row (zeron derived dispatch config from
    /// the chat row the same way — sessions.ts:601-620); dispatch's engine-owned
    /// resume then reattaches the prior harness conversation.
    ///
    /// Turn-boundary drivers retain explicit steers until their next boundary.
    async fn deliver_prompt(
        &self,
        sessions: &SessionsEngine,
        handle: &Arc<ChatDocHandle>,
        prompt: &str,
        message_id: Option<String>,
        issued_at: i64,
        computer_generation: Option<u64>,
    ) -> Result<(SessionCommandStatus, Option<String>), EngineError> {
        let chat_id = &handle.chat_id;
        if self.take_goal_clear(sessions, handle, message_id.as_deref(), prompt, issued_at) {
            return Ok((SessionCommandStatus::Applied, Some("goal cleared".into())));
        }
        // Explicit steering uses the run mailbox when the agent reads it
        // mid-turn. A turn-boundary agent would read it only after the turn,
        // so it waits in the queue, ahead of ordinary rows, and reaches the
        // transcript when it is actually delivered. Never interrupt to hurry
        // steering.
        let prompt = self.resolve_prompt_attachments(prompt);
        let computer_control =
            self.computer_control_for(sessions, handle, &prompt, None, computer_generation);
        // A live turn without a mailbox can't take it either: the fresh
        // dispatch below would interrupt it.
        let unsteerable_turn =
            sessions.turn_in_flight(chat_id) && !sessions.live_run_steerable(chat_id);
        if !prompt.trim().is_empty()
            && (unsteerable_turn || sessions.defers_to_turn_end(chat_id, None))
        {
            let id = message_id.unwrap_or_else(new_id);
            self.hold_until_turn_end(
                handle,
                &id,
                &prompt,
                issued_at,
                true,
                computer_generation,
                None,
            )?;
            return Ok((
                SessionCommandStatus::Applied,
                Some("held until the turn ends".into()),
            ));
        }
        if self.computer_flip_waits(sessions, chat_id, computer_control) {
            self.hold_for_turn_end(chat_id, &prompt, message_id.as_deref(), computer_generation)?;
            return Ok((
                SessionCommandStatus::Applied,
                Some("held until the turn ends".into()),
            ));
        }
        if let Some(message_id) = message_id.as_deref() {
            let opens = !sessions.turn_in_flight(chat_id);
            self.note_mission_turn(sessions, chat_id, message_id, &prompt, true, opens);
        }
        // The transcript shows the send while mailbox backpressure holds it.
        // A pending agent update instead holds it in the queue below, where a
        // transcript copy would duplicate it until the update finishes; so
        // would a steer whose stop of the turn does not settle.
        if !sessions.live_run_update_pending(chat_id)
            && !sessions.steer_stops_turn(chat_id, &prompt)
            && let Some(message_id) = message_id.as_deref()
            && let Err(err) =
                handle.write_user_message(message_id, &prompt, issued_at.min(now_ms()))
        {
            tracing::warn!(chat = %chat_id, error = %err, "canonical user-message write failed");
        }
        // A steer is read at once: while a command runs, its turn stops in
        // place first (the runtime and its background work stay).
        let stopped_before = lock(&handle.stopped_by).clone();
        // A message while a Tandem chat's executor works is the planner's:
        // the dispatch below carries the chat's own model to the live run.
        let to_planner = sessions.tandem().executing(chat_id);
        let outcome = if to_planner {
            SteerOutcome::NotSteerable
        } else {
            sessions
                .steer_now(
                    chat_id,
                    &prompt,
                    Vec::new(),
                    message_id.clone(),
                    Some(computer_control),
                    issued_at,
                )
                .await?
        };
        match outcome {
            SteerOutcome::Accepted => {
                handle.queue_paused.store(false, Ordering::Release);
                self.offer_person_message_wake(chat_id, message_id.as_deref(), &prompt);
                Ok((SessionCommandStatus::Applied, None))
            }
            SteerOutcome::NotSteerable => {
                if let Some(message_id) = message_id.as_deref() {
                    self.note_mission_turn(sessions, chat_id, message_id, &prompt, true, true);
                    handle.write_user_message(message_id, &prompt, issued_at.min(now_ms()))?;
                }
                let request = sessions
                    .last_request(chat_id)
                    .or_else(|| self.request_from_chat_row(chat_id, &prompt));
                let Some(mut request) = request else {
                    return Ok((
                        SessionCommandStatus::Rejected,
                        Some("no live run and no prior run config".into()),
                    ));
                };
                // The last run of a Tandem chat may have been its executor's.
                if let Some(config) = self
                    .workspace()
                    .and_then(|ws| ws.chat(chat_id).ok().flatten())
                    .filter(|chat| chat.tandem().is_some())
                    .and_then(|chat| chat.config)
                {
                    request.model = config.model;
                    request.reasoning = config.reasoning;
                    request.model_options = config.model_options;
                }
                request.prompt = prompt.clone();
                request.resume = None; // dispatch re-derives the harness session
                // A reused config must not re-inline the PREVIOUS turn's
                // images; this prompt's own refs (if any) ride its text.
                request.attachments = Vec::new();
                request.computer_control = computer_control;
                let harness = self.harness_for_request(chat_id, &request);
                self.dispatch_with_source_context(
                    sessions,
                    chat_id,
                    harness,
                    request,
                    message_id.clone(),
                )
                .await?;
                self.offer_person_message_wake(chat_id, message_id.as_deref(), &prompt);
                handle.queue_paused.store(false, Ordering::Release);
                Ok((
                    SessionCommandStatus::Applied,
                    Some("queued as new turn".into()),
                ))
            }
            SteerOutcome::DeferredByUpdate => {
                let id = message_id.unwrap_or_else(new_id);
                self.hold_until_turn_end(
                    handle,
                    &id,
                    &prompt,
                    issued_at,
                    true,
                    computer_generation,
                    None,
                )?;
                // The completed turn's status publication normally re-drains
                // this queue. Also cover completion racing the enqueue itself.
                self.drain_queue(handle).await;
                Ok((
                    SessionCommandStatus::Applied,
                    Some("held until the agent update finishes".into()),
                ))
            }
            SteerOutcome::WaitsForTurnEnd => {
                let id = message_id.unwrap_or_else(new_id);
                {
                    let _drain = handle.drain_lock.lock().await;
                    let stopped = *lock(&handle.stopped_by) != stopped_before;
                    self.hold_until_turn_end(
                        handle,
                        &id,
                        &prompt,
                        issued_at,
                        true,
                        computer_generation,
                        None,
                    )?;
                    // A Stop sent during the wait holds it back with the rest.
                    if stopped {
                        handle.queue_paused.store(true, Ordering::Release);
                    }
                }
                self.drain_queue(handle).await;
                Ok((
                    SessionCommandStatus::Applied,
                    Some("held until the turn ends".into()),
                ))
            }
        }
    }

    fn hold_for_turn_end(
        &self,
        chat_id: &str,
        prompt: &str,
        message_id: Option<&str>,
        computer_generation: Option<u64>,
    ) -> Result<(), EngineError> {
        let handle = self.open(chat_id)?;
        handle.doc.push_queued(&QueuedMessage {
            config: None,
            id: message_id.map(str::to_string).unwrap_or_else(new_id),
            text: prompt.to_string(),
            attachments: Vec::new(),
            hold_for_turn_end: false,
            from_chat_id: None,
            issued_by: self.inner.config.device_id.clone(),
            issued_at: now_ms(),
            edited_at: None,
            delivery_gate: None,
            send_now: None,
            awaiting_files: false,
            computer_generation,
            delegated_tasks: Vec::new(),
            task_steps: Vec::new(),
            input_request: None,
            engine_sent: false,
        })?;
        handle.publish_queue();
        Ok(())
    }

    fn computer_control_for(
        &self,
        sessions: &SessionsEngine,
        handle: &ChatDocHandle,
        text: &str,
        from_chat_id: Option<&str>,
        stamped_generation: Option<u64>,
    ) -> bool {
        sessions.resolve_computer_control(
            &handle.chat_id,
            handle.doc.computer_generation(),
            text,
            from_chat_id.is_none(),
            stamped_generation,
        )
    }

    /// d38: a Computer flag flip waits for the turn boundary, never interrupts.
    fn computer_flip_waits(
        &self,
        sessions: &SessionsEngine,
        chat_id: &str,
        computer_control: bool,
    ) -> bool {
        sessions.turn_in_flight(chat_id)
            && sessions
                .live_computer_control(chat_id)
                .is_some_and(|live| live != computer_control)
    }

    async fn capture_source_context(&self, cwd: &str) -> Option<ConversationSourceContext> {
        self.inner.repos.get()?.source_context(cwd).await
    }

    async fn restore_removed_worktree(&self, sessions: &SessionsEngine, chat_id: &str, cwd: &str) {
        let path = std::path::Path::new(cwd);
        if !path.is_absolute() || path.exists() {
            return;
        }
        let (Some(repos), Some(workspace)) = (self.inner.repos.get(), self.workspace()) else {
            return;
        };
        let Some(chat) = workspace.chat(chat_id).ok().flatten() else {
            return;
        };
        let Some(space) = chat
            .space_id
            .as_deref()
            .and_then(|id| workspace.space(id).ok().flatten())
        else {
            return;
        };
        let branch = chat
            .work_tree
            .as_ref()
            .and_then(|work_tree| work_tree.branch.as_deref())
            .or(chat.branch.as_deref());
        match repos
            .restore_worktree(std::path::Path::new(&space.path), path, branch)
            .await
        {
            Ok(branch) => {
                tracing::info!(chat = %chat_id, cwd = %cwd, branch = %branch, "removed worktree restored for run");
                sessions.write_system_note(
                    chat_id,
                    &format!("Recreated the deleted worktree {cwd} on {branch}"),
                    None,
                );
            }
            Err(err) => {
                tracing::warn!(chat = %chat_id, cwd = %cwd, error = %err, "removed worktree restore failed");
            }
        }
    }

    fn note_mission_turn(
        &self,
        sessions: &SessionsEngine,
        chat_id: &str,
        message_id: &str,
        typed: &str,
        person: bool,
        opens: bool,
    ) {
        let person = person && zeron_proto::agent_messages::agent_message_sender(typed).is_none();
        if !person || typed == zeron_proto::RESUME_PROMPT {
            return;
        }
        let command = zeron_proto::invocation::leading_command(typed).is_some()
            || zeron_proto::invocation::invocation_links(typed)
                .first()
                .is_some_and(|(range, invocation)| {
                    matches!(invocation, zeron_proto::invocation::Invocation::Command { .. })
                        && typed[..range.start].trim().is_empty()
                });
        let mission = !command && sessions.mission(chat_id).is_some();
        // A message read mid-turn never clears a goal the lead has not planned for yet.
        if mission || opens {
            sessions.set_mission_turn(chat_id, mission.then_some(message_id));
        }
    }

    /// Every fresh harness dispatch crosses this boundary, including
    /// steer/input fallbacks and crash recovery. Capture immediately before
    /// dispatch so the conversation records the checkout it works in (the
    /// worktree it moved to, else the run's folder), rather than whichever
    /// checkout state was current on an earlier turn.
    pub(crate) async fn dispatch_with_source_context(
        &self,
        sessions: &SessionsEngine,
        chat_id: &str,
        harness: HarnessId,
        request: zeron_proto::RunRequest,
        message_id: Option<String>,
    ) -> Result<String, EngineError> {
        if let Ok(handle) = self.open_local(chat_id) {
            for request_id in open_questions(&handle) {
                if let Err(err) = handle.doc.resolve_input(&request_id, Some(&[]), now_ms()) {
                    tracing::warn!(chat = %chat_id, request = %request_id, error = %err,
                        "open question close failed");
                }
            }
        }
        self.restore_removed_worktree(sessions, chat_id, &request.cwd)
            .await;
        let work_tree = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
            .and_then(|chat| {
                chat.live_work_tree()
                    .map(|work_tree| work_tree.path.clone())
            });
        let source = work_tree.as_deref().unwrap_or(&request.cwd);
        if let Some(workspace) = self.workspace()
            && let Some(context) = self.capture_source_context(source).await
            && let Err(err) = workspace.set_chat_source_context(chat_id, &context)
        {
            tracing::warn!(chat = %chat_id, error = %err, "conversation source stamp failed");
        }
        sessions
            .dispatch(chat_id, harness, request, message_id)
            .await
    }

    async fn materialize_worktree(
        &self,
        chat_id: &str,
        spec: &zeron_proto::WorktreeSpec,
    ) -> Result<(String, Option<zeron_proto::Worktree>), EngineError> {
        if let Some(ws) = self.workspace()
            && let Ok(Some(chat)) = ws.chat(chat_id)
            && let Some(cwd) = chat.cwd
            && crate::workspace_host::linked_worktree_root(std::path::Path::new(&cwd)).is_some_and(
                |root| same_file::is_same_file(&root, &spec.repo_path).unwrap_or(false),
            )
        {
            tracing::info!(chat = %chat_id, cwd = %cwd, "worktree spec: reusing the chat's existing worktree");
            return Ok((cwd, None));
        }
        let repos = self
            .inner
            .repos
            .get()
            .ok_or_else(|| EngineError::Other("repos engine not wired".into()))?;
        // A repository without a commit has nothing to check out: a worktree of it would be empty.
        if repos
            .head_sha(std::path::Path::new(&spec.repo_path))
            .await
            .is_ok_and(|sha| sha.is_none())
        {
            tracing::info!(chat = %chat_id, repo = %spec.repo_path, "worktree spec: repository has no commit, running in the checkout");
            return Ok((spec.repo_path.clone(), None));
        }
        let worktree = repos
            .create_worktree(std::path::Path::new(&spec.repo_path), &spec.base)
            .await?;
        tracing::info!(
            chat = %chat_id,
            path = %worktree.path,
            branch = %worktree.branch,
            "worktree materialized for run"
        );
        Ok((worktree.path.clone(), Some(worktree)))
    }

    fn complete_worktree_setup_handoff(
        &self,
        command_id: &str,
        chat_id: &str,
        spec: &zeron_proto::WorktreeSpec,
        fresh_worktree: Option<&zeron_proto::Worktree>,
    ) {
        let Some((project_actions, terminals)) = self.inner.project_action_runtime.get() else {
            return;
        };
        let outcome = match (spec.space_id.as_deref(), fresh_worktree) {
            (Some(space_id), Some(worktree)) => self
                .resolve_and_launch_worktree_setup(
                    project_actions,
                    terminals,
                    space_id,
                    spec,
                    worktree,
                )
                .unwrap_or_else(|err| ProjectActionSetupHandoff {
                    setup_action: None,
                    setup_error: Some(err.to_string()),
                }),
            _ => ProjectActionSetupHandoff {
                setup_action: None,
                setup_error: None,
            },
        };
        if let Some(run) = &outcome.setup_action {
            let _ = terminals.associate_chat(&run.terminal.id, chat_id);
        }
        project_actions.complete_setup_handoff(command_id, chat_id, outcome);
    }

    fn resolve_and_launch_worktree_setup(
        &self,
        project_actions: &ProjectActionsStore,
        terminals: &Terminals,
        space_id: &str,
        spec: &zeron_proto::WorktreeSpec,
        worktree: &zeron_proto::Worktree,
    ) -> Result<ProjectActionSetupHandoff, EngineError> {
        let workspace = self
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace host not wired".into()))?;
        let space = workspace
            .space(space_id)?
            .ok_or_else(|| EngineError::Other("Project not found".into()))?;
        if space.device_id != self.inner.config.device_id {
            return Err(EngineError::Other(
                "Project belongs to another device".into(),
            ));
        }
        let project_root = std::fs::canonicalize(&space.path)?;
        let requested_root = std::fs::canonicalize(&spec.repo_path)?;
        if project_root != requested_root {
            return Err(EngineError::Other(
                "Project path does not match worktree repository".into(),
            ));
        }
        let setup_action = project_actions
            .setup_action(space_id, std::path::Path::new(&space.path))?
            .map(|action| {
                launch_project_setup_action(
                    terminals,
                    &action,
                    &project_root,
                    std::path::Path::new(&worktree.path),
                    120,
                    32,
                )
            })
            .transpose()?;
        Ok(ProjectActionSetupHandoff {
            setup_action,
            setup_error: None,
        })
    }

    pub(crate) fn request_from_chat_row(
        &self,
        chat_id: &str,
        prompt: &str,
    ) -> Option<zeron_proto::RunRequest> {
        let workspace = self.workspace()?;
        let chat = match workspace.chat(chat_id) {
            Ok(chat) => chat?,
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "workspace chat read failed");
                return None;
            }
        };
        let config = chat.config;
        let permission_mode = config.as_ref().map(|c| c.access).unwrap_or_default();
        Some(zeron_proto::RunRequest {
            mcp: None,
            prompt: prompt.to_string(),
            harness: config.as_ref().map(|c| c.harness),
            model: config.as_ref().and_then(|c| c.model.clone()),
            reasoning: config.as_ref().and_then(|c| c.reasoning),
            model_options: config
                .as_ref()
                .map(|c| c.model_options.clone())
                .unwrap_or_default(),
            cwd: chat.cwd.unwrap_or_default(),
            sandbox: config
                .as_ref()
                .map(|c| c.sandbox)
                .unwrap_or(zeron_proto::SandboxLevel::WorkspaceWrite),
            auto_approve: false,
            access: permission_mode,
            plan: config.as_ref().is_some_and(|c| c.plan),
            code_mode: false,
            zeron_mcp_only: false,
            attachments: Vec::new(),
            resume: None,
            worktree: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: config
                .as_ref()
                .map(|c| c.disabled_tools.clone())
                .unwrap_or_default(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        })
    }

    fn save_snapshot(&self, handle: &ChatDocHandle) {
        self.persist(handle, false);
    }

    fn save_snapshot_compacted(&self, handle: &ChatDocHandle) {
        self.persist(handle, true);
    }

    fn persist(&self, handle: &ChatDocHandle, compact: bool) {
        if handle.retired.load(Ordering::Relaxed) {
            let thin_on_disk = matches!(
                self.inner.store.snapshot_epoch(&handle.chat_id),
                Ok(epoch) if epoch >= crate::chat2_host::CHAT2_DOC_EPOCH
            );
            if thin_on_disk {
                return;
            }
        }
        if let Some(persistence) = &handle.persistence {
            if compact {
                persistence.compact_sync();
            } else {
                persistence.flush_sync();
            }
            return;
        }
        match handle.doc.export_snapshot() {
            Ok(bytes) => {
                handle.snapshot_bytes.store(bytes.len(), Ordering::Relaxed);
                if let Err(err) = self.inner.store.save_snapshot(&handle.chat_id, &bytes) {
                    tracing::warn!(chat = %handle.chat_id, error = %err, "snapshot save failed");
                }
            }
            Err(err) => {
                tracing::warn!(chat = %handle.chat_id, error = %err, "snapshot export failed");
            }
        }
    }

    pub(crate) fn persist_fork(&self, handle: &ChatDocHandle) -> Result<(), EngineError> {
        let bytes = handle.doc.export_snapshot()?;
        self.inner.store.save_snapshot(&handle.chat_id, &bytes)?;
        handle.snapshot_bytes.store(bytes.len(), Ordering::Relaxed);
        Ok(())
    }

    pub fn checkpoint_store(&self) -> bool {
        self.inner.store.flush_for_sleep()
    }

    pub fn store(&self) -> &Arc<DocsStore> {
        &self.inner.store
    }

    pub fn prepare_for_version_change(&self) {
        self.inner.store.stop_snapshot_deltas();
        self.flush_all();
        self.checkpoint_store();
    }

    pub fn flush_all(&self) {
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            self.save_snapshot_compacted(&handle);
        }
    }

    pub fn disconnect_edge(&self) {
        self.inner.edge_disconnected.store(true, Ordering::Release);
        let handles: Vec<_> = lock(&self.inner.handles).values().cloned().collect();
        for handle in handles {
            lock(&handle.chat2).take();
        }
    }
}

fn threshold_checkpoint_due(row_bytes: u64, row_count: u64, snapshot_bytes: u64) -> bool {
    const BASE_ROW_BYTES: u64 = 512 * 1024;
    const BASE_ROWS: u64 = 200;
    const MAX_ROW_BYTES: u64 = 2 * 1024 * 1024;
    const MAX_ROWS: u64 = 2_000;
    let byte_bound = (snapshot_bytes / 16).clamp(BASE_ROW_BYTES, MAX_ROW_BYTES);
    let row_bound = (snapshot_bytes / (64 * 1024)).clamp(BASE_ROWS, MAX_ROWS);
    row_bytes > byte_bound || row_count > row_bound
}

#[cfg(test)]
mod sends_before_tests {
    use super::*;

    fn command(id: &str, device: &str, payload: SessionCommandPayload) -> SessionCommandEntry {
        SessionCommandEntry {
            id: id.into(),
            payload,
            issued_by: device.into(),
            issued_at: 0,
            based_on: None,
            expires_at: None,
            status: SessionCommandStatus::Pending,
            resolution: None,
            computer_generation: None,
        }
    }

    fn steer(id: &str, device: &str) -> SessionCommandEntry {
        let payload = SessionCommandPayload::Steer {
            prompt: "go on".into(),
            message_id: Some(format!("m-{id}")),
        };
        command(id, device, payload)
    }

    /// A Stop covers the sends its own device queued ahead of it. Another
    /// device's send starts a turn the Stop's sender may never have seen,
    /// and one queued after the Stop is not its to cancel.
    #[test]
    fn a_stop_covers_only_its_own_devices_earlier_sends() {
        let stop = command(
            "stop",
            "phone",
            SessionCommandPayload::Interrupt { teardown: false },
        );
        let commands = [
            steer("a", "phone"),
            steer("b", "desk"),
            stop.clone(),
            steer("c", "phone"),
        ];
        assert_eq!(
            sends_before(&commands, &stop),
            HashSet::from(["m-a".to_string()])
        );
    }
}

#[cfg(test)]
mod threshold_checkpoint_tests {
    use super::threshold_checkpoint_due as due;
    const MB: u64 = 1024 * 1024;

    #[test]
    fn small_chats_keep_the_original_bound() {
        for snapshot in [0, 100 * 1024, 4 * MB, 8 * MB] {
            assert!(!due(512 * 1024, 200, snapshot));
            assert!(due(512 * 1024 + 1, 0, snapshot));
            assert!(due(0, 201, snapshot));
        }
    }

    #[test]
    fn a_big_chat_waits_for_rows_worth_its_upload() {
        let whale = 47 * MB;
        assert!(!due(100 * 1024, 201, whale));
        assert!(!due(2 * MB, 752, whale));
        assert!(due(0, 753, whale));
        assert!(due(2 * MB + 1, 0, whale));
    }

    #[test]
    fn bounds_never_pass_the_rooms_alert_line() {
        assert!(due(2 * MB + 1, 0, 4096 * MB));
        assert!(due(0, 2_001, 4096 * MB));
        assert!(!due(2 * MB, 2_000, 4096 * MB));
    }
}

/// The questions the newest settled reply left open (an `ask_user` lapse, a run that died):
/// the app answers only the newest reply's, so a turn starting past them closes them.
fn open_questions(handle: &ChatDocHandle) -> Vec<String> {
    let Ok(entries) = handle.doc.read_entries_shared() else {
        return Vec::new();
    };
    entries
        .iter()
        .rev()
        .find(|e| e.role == MessageRole::Assistant)
        .filter(|e| e.status != Some(MessageStatus::Streaming))
        .map(|e| {
            e.parts
                .iter()
                .filter_map(|p| match p {
                    MessagePart::Input {
                        request_id,
                        questions,
                        resolved: false,
                        ..
                    } if !questions.iter().any(|q| q.is_computer() || q.is_secret()) => {
                        Some(request_id.clone())
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The resumed-turn prompt for answers to a question whose run died: each
/// answer paired with its question text so the reattached conversation reads
/// naturally. Pure.
pub fn respond_input_prompt(
    questions: &[UserInputQuestion],
    answers: &[UserInputAnswer],
) -> String {
    let mut lines = vec!["Answering your earlier question:".to_string()];
    for answer in answers {
        let mut picked = answer.labels.join(", ");
        if let Some(note) = answer.note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            picked = format!("{picked} (note: {note})");
        }
        let question = questions
            .iter()
            .find(|q| q.id == answer.question_id)
            .map(|q| q.question.trim())
            .filter(|q| !q.is_empty());
        match question {
            Some(question) => lines.push(format!("{question} — {picked}")),
            None => lines.push(picked),
        }
    }
    lines.join("\n")
}

fn encode_part_segment(part_id: &str) -> String {
    let mut out = String::with_capacity(part_id.len());
    for byte in part_id.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod transfer_progress_tests {
    use super::{
        DocHost, DocHostConfig, TRANSFER_PARALLEL, TRANSFER_START, TransferProgressGuard,
        some_at_once,
    };
    use std::sync::Arc;

    fn host() -> (tempfile::TempDir, DocHost) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path()).expect("store opens"));
        let host = DocHost::new(
            store,
            DocHostConfig {
                device_id: "dev-test".into(),
                default_harness: zeron_proto::HarnessId::Mock,
                edge: None,
            },
        );
        (dir, host)
    }

    #[tokio::test]
    async fn a_commit_in_a_watched_whale_costs_what_it_changed() {
        let (_dir, host) = host();
        let source = zeron_doc::SessionDoc::init("watched-whale").unwrap();
        for i in 0..3000 {
            source
                .push_message(&zeron_doc::SessionMessageEntry {
                    from_chat_id: None,
                    fork_import: false,
                    answers_request_id: None,
                    id: format!("row-{i}"),
                    role: zeron_doc::MessageRole::User,
                    parts: vec![zeron_doc::MessagePart::Text {
                        id: "text".into(),
                        text: "x".repeat(2048),
                    }],
                    created_at: i,
                    device_id: "remote".into(),
                    status: None,
                    continuation_of: None,
                    duration_ms: None,
                })
                .unwrap();
        }
        host.inner
            .store
            .save_snapshot_with_cursor("watched-whale", &source.export_snapshot().unwrap(), 0, 2)
            .unwrap();
        drop(source);
        let handle = host.open("watched-whale").unwrap();
        let start = std::time::Instant::now();
        let rx = handle.watch_messages();
        let attach = start.elapsed();
        assert_eq!(rx.borrow().entries.len(), 3000);

        let mut writer = zeron_doc::SegmentWriter::begin(handle.doc(), "reply", "dev-test", 1).unwrap();
        let mut commits = std::time::Duration::ZERO;
        for n in 1..=5 {
            let words = "streamed ".repeat(n);
            writer
                .sync(&[zeron_doc::MessagePart::Text { id: "t".into(), text: words.clone() }])
                .unwrap();
            let start = std::time::Instant::now();
            handle.publish_messages_if_watched();
            commits += start.elapsed();
            let published = rx.borrow().entries.clone();
            assert_eq!(published.len(), 3001);
            assert_eq!(
                published.last().unwrap().parts,
                vec![zeron_doc::MessagePart::Text { id: "t".into(), text: words }],
            );
        }
        let commit = commits / 5;
        eprintln!("watched whale: attach {attach:?}, a commit {commit:?}");
        assert!(
            commit * 5 < attach,
            "a commit ({commit:?}) should cost far less than reading the whole chat ({attach:?})"
        );
        let published: Vec<_> = rx.borrow().entries.iter().map(|e| (**e).clone()).collect();
        assert_eq!(handle.doc().read_entries_whole().unwrap(), published);
    }

    #[tokio::test]
    async fn waiting_messages_in_a_whale_cost_what_waits() {
        let (_dir, host) = host();
        let source = zeron_doc::SessionDoc::init("waiting-whale").unwrap();
        for i in 0..3000 {
            source
                .push_message(&zeron_doc::SessionMessageEntry {
                    from_chat_id: None,
                    fork_import: false,
                    answers_request_id: None,
                    id: format!("row-{i}"),
                    role: zeron_doc::MessageRole::User,
                    parts: vec![zeron_doc::MessagePart::Text {
                        id: "text".into(),
                        text: "x".repeat(2048),
                    }],
                    created_at: i,
                    device_id: "remote".into(),
                    status: None,
                    continuation_of: None,
                    duration_ms: None,
                })
                .unwrap();
        }
        host.inner
            .store
            .save_snapshot_with_cursor("waiting-whale", &source.export_snapshot().unwrap(), 0, 2)
            .unwrap();
        drop(source);
        let handle = host.open("waiting-whale").unwrap();
        let start = std::time::Instant::now();
        let whole = handle.doc().read_entries_whole().unwrap();
        let read = start.elapsed();
        assert_eq!(whole.len(), 3000);
        assert!(host.waiting_messages("waiting-whale").unwrap().is_empty());
        let start = std::time::Instant::now();
        for _ in 0..5 {
            assert!(host.waiting_messages("waiting-whale").unwrap().is_empty());
        }
        let each = start.elapsed() / 5;
        eprintln!("waiting whale: whole read {read:?}, waiting_messages {each:?}");
        assert!(each * 5 < read, "waiting_messages ({each:?}) should cost far less than a whole read ({read:?})");
    }

    #[tokio::test]
    async fn whale_snapshot_opens_and_reopens_without_network() {
        let (_dir, host) = host();
        let source = zeron_doc::SessionDoc::init("persisted-whale").unwrap();
        for i in 0..2000 {
            source
                .push_message(&zeron_doc::SessionMessageEntry {
                    id: format!("row-{i}"),
                    role: zeron_doc::MessageRole::User,
                    parts: vec![zeron_doc::MessagePart::Text {
                        id: "text".into(),
                        text: "x".repeat(2048),
                    }],
                    created_at: i,
                    device_id: "remote".into(),
                    status: None,
                    continuation_of: None,
                    from_chat_id: None,
                    fork_import: false,
                    answers_request_id: None,
                    duration_ms: None,
                })
                .unwrap();
        }
        host.inner
            .store
            .save_snapshot_with_cursor("persisted-whale", &source.export_snapshot().unwrap(), 0, 2)
            .unwrap();
        drop(source);
        let start = std::time::Instant::now();
        let handle = host.open("persisted-whale").unwrap();
        let rx = handle.watch_messages();
        assert_eq!(rx.borrow().entries.len(), 2000);
        eprintln!("offline whale cold open: {:?}", start.elapsed());
        drop(rx);
        handle.publish_messages_if_watched();
        let start = std::time::Instant::now();
        assert_eq!(handle.watch_messages().borrow().entries.len(), 2000);
        eprintln!("offline whale rebuilt mirror: {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn transcript_attach_and_unwatched_clear_share_a_critical_section() {
        let (_dir, host) = host();
        let handle = host.open("cached").unwrap();
        handle
            .write_user_message("row", "locally persisted transcript", 0)
            .unwrap();
        let rx = handle.watch_messages();
        assert_eq!(rx.borrow().entries.len(), 1);
        drop(rx);

        let guard = super::lock(&handle.transcript_import);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker_handle = handle.clone();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            worker_handle.publish_messages_if_watched();
            done_tx.send(()).unwrap();
        });
        started_rx.recv().unwrap();
        let result = done_rx.recv_timeout(std::time::Duration::from_millis(100));
        let rx = handle.messages_tx.subscribe();
        drop(guard);
        worker.join().unwrap();
        assert!(
            matches!(result, Err(std::sync::mpsc::RecvTimeoutError::Timeout)),
            "unwatched clear escaped attach's critical section"
        );
        assert_eq!(rx.borrow().entries.len(), 1, "no empty reset after attach");
        drop(rx);
        handle.publish_messages_if_watched();
        assert!(handle.messages_tx.borrow().entries.is_empty());
        assert_eq!(
            handle.watch_messages().borrow().entries.len(),
            1,
            "offline reopen rebuilds from local content"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slices_go_a_few_at_once_and_count_only_without_a_gap() {
        use std::cell::Cell;
        let (out, most) = (Cell::new(0), Cell::new(0));
        let send = |takes_ms: u64| {
            let (out, most) = (&out, &most);
            move |seq: u64| async move {
                out.set(out.get() + 1);
                most.set(most.get().max(out.get()));
                tokio::time::sleep(std::time::Duration::from_millis(takes_ms)).await;
                out.set(out.get() - 1);
                if seq == 7 { Err("lost") } else { Ok(seq) }
            }
        };
        let mut reached = 0;
        let taken = |answer: Result<u64, _>, reached: &mut u64| {
            assert_eq!(answer?, *reached);
            *reached += 1;
            Ok(())
        };
        let ended = some_at_once(0..20, send(50), |answer| taken(answer, &mut reached)).await;
        assert_eq!((ended, reached), (Err("lost"), 7), "the later ones on their way don't count");

        reached = 8;
        most.set(0);
        out.set(0);
        let began = tokio::time::Instant::now();
        some_at_once(8..48, send(220), |answer| taken(answer, &mut reached)).await.unwrap();
        println!("40 slices, each answered after 220 ms: {:?}", began.elapsed());
        assert_eq!((reached, most.get()), (48, TRANSFER_PARALLEL));
        assert!(began.elapsed() < std::time::Duration::from_millis(220 * 40 / 3));

        most.set(0);
        out.set(0);
        some_at_once(48..60, send(2_000), |answer| taken(answer, &mut reached)).await.unwrap();
        assert_eq!(most.get(), TRANSFER_START, "a slow link has no more than two ahead of a keystroke");
    }

    #[test]
    fn set_upserts_by_upload_id_and_clear_retires_only_its_entry() {
        let (_dir, host) = host();
        let rx = host.watch_transfers();
        assert!(rx.borrow().is_empty());

        host.transfer_progress_set("u1", "a.png", 0, 1_000);
        host.transfer_progress_set("u2", "b.png", 0, 400);
        host.transfer_progress_set("u1", "a.png", 300, 1_000);
        let snapshot = rx.borrow().clone();
        assert_eq!(snapshot.len(), 2, "upsert must not duplicate u1");
        let u1 = snapshot.iter().find(|t| t.upload_id == "u1").unwrap();
        assert_eq!((u1.done, u1.total), (300, 1_000));

        host.transfer_progress_clear("u1");
        let snapshot = rx.borrow().clone();
        assert_eq!(snapshot.len(), 1, "u2 must survive u1's retirement");
        assert_eq!(snapshot[0].upload_id, "u2");
    }

    #[test]
    fn guard_retires_the_entry_on_every_exit_path() {
        let (_dir, host) = host();
        let rx = host.watch_transfers();
        host.transfer_progress_set("u1", "a.png", 0, 9);
        {
            let _guard = TransferProgressGuard {
                host: &host,
                upload_id: "u1",
            };
            assert_eq!(rx.borrow().len(), 1);
        }
        assert!(
            rx.borrow().is_empty(),
            "a failed attempt must not leave a phantom ring behind"
        );
    }

    #[test]
    fn late_subscriber_sees_current_set_first() {
        let (_dir, host) = host();
        host.transfer_progress_set("u1", "a.png", 750, 1_000);
        let rx = host.watch_transfers();
        assert_eq!(rx.borrow().len(), 1);
        assert_eq!(rx.borrow()[0].done, 750);
    }
}

#[cfg(test)]
mod source_context_tests {
    use super::{DocHost, DocHostConfig};
    use std::process::Command;
    use std::sync::Arc;

    fn git(repo: &std::path::Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(repo)
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?} failed");
    }

    #[tokio::test]
    async fn capture_source_context_reads_the_dispatch_checkout() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "feature/captured"]);
        git(&repo, &["config", "user.name", "Zeron Test"]);
        git(&repo, &["config", "user.email", "zeron@example.com"]);
        std::fs::write(repo.join("README.md"), "capture\n").unwrap();
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-m", "capture"]);

        let store =
            Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs")).expect("store opens"));
        let host = DocHost::new(
            store,
            DocHostConfig {
                device_id: "device-a".into(),
                default_harness: zeron_proto::HarnessId::Mock,
                edge: None,
            },
        );
        host.set_repos(crate::repos::Repos::new(
            &dir.path().join("data"),
            "device-a",
        ));

        let context = host
            .capture_source_context(repo.to_str().unwrap())
            .await
            .expect("source context");
        assert_eq!(context.branch, "feature/captured");
        assert_eq!(context.cwd, repo.to_string_lossy());
        assert_eq!(
            context.repo_root,
            repo.canonicalize().unwrap().to_string_lossy()
        );
        assert!(context.head_sha.is_some());
        assert!(!context.checkout_id.is_empty());
    }
}

#[cfg(test)]
mod degrade_grace_tests {
    use super::{DEGRADE_GRACE, DegradeGrace, GraceKey};
    use std::time::{Duration, Instant};

    #[test]
    fn blips_shorter_than_the_grace_never_report() {
        let mut g = DegradeGrace::default();
        let t0 = Instant::now();
        assert!(!g.degraded(GraceKey::Chat("c1"), true, t0));
        assert!(!g.degraded(GraceKey::Chat("c1"), true, t0 + Duration::from_millis(300)));
        assert!(!g.degraded(GraceKey::Chat("c1"), false, t0 + Duration::from_millis(600)));
        assert!(!g.degraded(GraceKey::Chat("c1"), true, t0 + Duration::from_secs(10)));
    }

    #[test]
    fn persistent_degradation_reports_after_the_grace_and_clears_instantly() {
        let mut g = DegradeGrace::default();
        let t0 = Instant::now();
        assert!(!g.degraded(GraceKey::Registry, true, t0));
        assert!(!g.degraded(GraceKey::Registry, true, t0 + DEGRADE_GRACE / 2));
        assert!(g.degraded(GraceKey::Registry, true, t0 + DEGRADE_GRACE));
        assert!(g.degraded(GraceKey::Registry, true, t0 + DEGRADE_GRACE * 3));
        assert!(!g.degraded(GraceKey::Registry, false, t0 + DEGRADE_GRACE * 4));
    }

    #[test]
    fn sources_are_independent_and_closed_chats_are_dropped() {
        let mut g = DegradeGrace::default();
        let t0 = Instant::now();
        assert!(!g.degraded(GraceKey::Chat("gone"), true, t0));
        assert!(!g.degraded(GraceKey::OsPath, true, t0));
        g.retain_chats(|id| id != "gone");
        assert!(g.chats.is_empty());
        assert!(g.degraded(GraceKey::OsPath, true, t0 + DEGRADE_GRACE));
    }

    #[tokio::test]
    async fn dormant_chat_clears_old_degradation_before_reconnection() {
        use super::{DocHost, DocHostConfig, EdgeConfig, lock};
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use zeron_proto::{ChatSyncState, HarnessId};

        let dir = tempfile::tempdir().unwrap();
        let host = DocHost::new(
            Arc::new(zeron_sync::DocsStore::open(dir.path()).unwrap()),
            DocHostConfig {
                device_id: "local".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("dormant").unwrap();
        lock(&host.inner.connectivity_grace)
            .chats
            .insert("dormant".into(), Instant::now() - DEGRADE_GRACE * 2);

        let dormant = host.compute_connectivity();
        assert_eq!(dormant.chats[0].sync_state, ChatSyncState::Local);
        assert!(dormant.chats[0].connected);
        assert!(!dormant.chats[0].delivery_live);
        assert!(
            !lock(&host.inner.connectivity_grace)
                .chats
                .contains_key("dormant")
        );

        handle.sync_requested.store(true, Ordering::Release);
        let waking = host.compute_connectivity();
        assert_eq!(waking.chats[0].sync_state, ChatSyncState::Waiting);
        assert!(waking.chats[0].connected);
        assert!(!waking.chats[0].delivery_live);

        lock(&host.inner.connectivity_grace)
            .chats
            .insert("dormant".into(), Instant::now() - DEGRADE_GRACE);
        assert!(!host.compute_connectivity().chats[0].connected);

        handle.sync_started.store(true, Ordering::Release);
        handle.sync_requested.store(false, Ordering::Release);
        let active = host.compute_connectivity();
        assert_eq!(active.chats[0].sync_state, ChatSyncState::Connecting);
        assert!(!active.chats[0].connected);
        assert!(!active.chats[0].delivery_live);
        host.shutdown_workers().await;
    }
}

#[cfg(test)]
mod part_segment_tests {
    use super::encode_part_segment;

    #[test]
    fn hash_and_colon_are_escaped_unreserved_pass_through() {
        assert_eq!(encode_part_segment("m1#c1"), "m1%23c1");
        assert_eq!(encode_part_segment("tool:call_9"), "tool%3Acall_9");
        assert_eq!(encode_part_segment("plain-id_0.diff~"), "plain-id_0.diff~");
    }
}

#[cfg(test)]
mod queued_message_prompt_tests {
    use super::{ATTACHMENT_ONLY_PROMPT, ATTACHMENT_PROMPT_HEADER, queued_message_prompt};

    #[test]
    fn dispatch_adds_the_attachment_transport_to_visible_queue_text() {
        let paths = vec!["/tmp/image.png".to_string()];
        assert_eq!(
            queued_message_prompt("inspect this", &paths),
            format!("inspect this\n\n{ATTACHMENT_PROMPT_HEADER}\n- /tmp/image.png")
        );
    }

    #[test]
    fn legacy_expanded_rows_are_not_expanded_twice() {
        let paths = vec!["/tmp/image.png".to_string()];
        let legacy = format!("inspect this\n\n{ATTACHMENT_PROMPT_HEADER}\n- /tmp/image.png");
        assert_eq!(queued_message_prompt(&legacy, &paths), legacy);
    }

    #[test]
    fn attachment_only_rows_get_a_non_empty_prompt_body() {
        let paths = vec!["/tmp/image.png".to_string()];
        assert_eq!(
            queued_message_prompt("", &paths),
            format!("{ATTACHMENT_ONLY_PROMPT}\n\n{ATTACHMENT_PROMPT_HEADER}\n- /tmp/image.png")
        );
    }
}

const ROLLED_BACK_NOTE: &str =
    "The Cloud machine stopped during this turn and lost its place. Send a message to continue.";

async fn chat_task(host: DocHost, weak: Weak<ChatDocHandle>, mut changed_rx: watch::Receiver<u64>) {
    let control_host = host.clone();
    let control_weak = weak.clone();
    let mut control_changes = changed_rx.clone();
    host.spawn_worker(async move {
        loop {
            let Some(handle) = control_weak.upgrade() else {
                break;
            };
            control_host.drain_command_kind(&handle, true).await;
            drop(handle);
            if control_changes.changed().await.is_err() {
                break;
            }
        }
    });
    if crate::runner::session().is_some() {
        let settling = host.clone();
        let settling_weak = weak.clone();
        host.spawn_worker(async move { settling.settle_rolled_back_turn(settling_weak).await });
    }
    {
        let Some(handle) = weak.upgrade() else { return };
        host.drain_commands(&handle).await;
        host.drain_queue(&handle).await;
    }
    let mut save_deadline: Option<tokio::time::Instant> = None;
    loop {
        let sleep_until = save_deadline.unwrap_or_else(tokio::time::Instant::now);
        tokio::select! {
            changed = changed_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let Some(handle) = weak.upgrade() else { break };
                let publishing = handle.clone();
                let published = tokio::task::spawn_blocking(move || {
                    publishing.publish_messages_if_watched();
                    publishing.publish_queue();
                });
                host.drain_commands(&handle).await;
                host.drain_queue(&handle).await;
                let _ = published.await;
                if save_deadline.is_none() {
                    save_deadline = Some(
                        tokio::time::Instant::now()
                            + std::time::Duration::from_millis(SNAPSHOT_DEBOUNCE_MS),
                    );
                }
            }
            _ = tokio::time::sleep_until(sleep_until), if save_deadline.is_some() => {
                save_deadline = None;
                let Some(handle) = weak.upgrade() else { break };
                if handle.persistence.is_none() { host.save_snapshot(&handle); }
                host.chat2_maintenance(&handle).await;
                host.evict_over_budget();
            }
        }
    }
}

#[cfg(test)]
mod publication_eviction_tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_clean_stop_leaves_zero_snapshot_deltas() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let ids = ["one", "two", "three"];
        let handles: Vec<_> = ids.iter().map(|id| host.open_local(id).unwrap()).collect();
        let edit = |round: usize| {
            for handle in &handles {
                let text = handle.doc.doc().get_text("body");
                text.insert(text.len_unicode(), &format!("round {round} ")).unwrap();
                handle.doc.doc().commit();
                handle.persistence.as_ref().unwrap().flush_sync();
            }
        };
        let deltas = || ids.iter().map(|id| store.snapshot_delta_stats(id).unwrap().0).sum::<u64>();
        for round in 0..3 {
            edit(round);
        }
        assert!(deltas() > 0, "the fixture made no deltas");
        host.flush_all();
        assert_eq!(deltas(), 0, "a clean stop left deltas behind");
        for handle in &handles {
            let (bytes, _, _) = store.load_snapshot_with_cursor(&handle.chat_id).unwrap().unwrap();
            let loaded = loro::LoroDoc::new();
            loaded.import(&bytes).unwrap();
            assert_eq!(loaded.get_deep_value(), handle.doc.doc().get_deep_value());
        }
        edit(3);
        assert!(deltas() > 0, "deltas resume after a clean stop that didn't end the process");
        host.prepare_for_version_change();
        assert_eq!(deltas(), 0, "a restart into another version left deltas behind");
        edit(4);
        edit(5);
        assert_eq!(deltas(), 0);
        drop(handles);
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn wakeup_handoff_waits_for_snapshot_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let handle = host.open_local("receipt").unwrap();
        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch("CREATE TRIGGER no_snapshot BEFORE INSERT ON snapshots BEGIN SELECT RAISE(FAIL,'disk unavailable'); END;").unwrap();
        handle
            .doc
            .doc()
            .get_text("body")
            .insert(0, "received before crash")
            .unwrap();
        handle.doc.doc().commit();
        assert!(
            !host.wakeup_is_durable(&handle),
            "cannot retire receipt while snapshot is only in memory"
        );
        tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
        assert!(!host.wakeup_is_durable(&handle));
        db.execute_batch("DROP TRIGGER no_snapshot;").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !host.wakeup_is_durable(&handle) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("receipt retires once the snapshot is on disk");
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_wake_check_never_saves_on_the_schedulers_thread() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let handle = host.open_local("streaming").unwrap();
        let persistence = handle.persistence.clone().expect("chat2 persister");
        let text = handle.doc.doc().get_text("body");
        text.insert(0, "streamed after catch-up").unwrap();
        handle.doc.doc().commit();
        let before = persistence.saves();
        for _ in 0..3 {
            let _ = host.wakeup_is_durable(&handle);
            assert_eq!(persistence.saves(), before, "the check saved on the caller's thread");
        }
        text.insert(text.len_unicode(), " more").unwrap();
        handle.doc.doc().commit();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !host.wakeup_is_durable(&handle) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a streaming chat's wake still retires");
        assert!(persistence.saves() - before <= 2);
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_disk_writes_pin_edits_and_resume_admission_after_recovery() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("failed").unwrap();
        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch("CREATE TRIGGER injected_disk_failure BEFORE INSERT ON chat_outbox WHEN NEW.doc_id='failed' BEGIN SELECT RAISE(FAIL,'injected disk failure'); END;").unwrap();
        handle
            .doc
            .doc()
            .get_text("body")
            .insert(0, "must survive a failed write")
            .unwrap();
        handle.doc.doc().commit();
        let other = host.open("waiting-for-storage").unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        assert_eq!(
            host.chat_sync_state("failed"),
            zeron_proto::ChatSyncState::StorageError
        );
        assert!(!other.sync_started.load(Ordering::Acquire));
        assert!(host.pinned(&handle));
        db.execute_batch("DROP TRIGGER injected_disk_failure;")
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while handle.publication_failed.load(Ordering::Acquire)
                || !other.sync_started.load(Ordering::Acquire)
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert!(lock(&handle.chat2_pending_local).is_empty());
        host.shutdown_workers().await;
        let reopened = DocHost::new(
            store,
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        assert_eq!(
            reopened
                .open_local("failed")
                .unwrap()
                .doc
                .doc()
                .get_text("body")
                .to_string(),
            "must survive a failed write"
        );
        reopened.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_checkpoint_obligation_write_is_retried_into_rejected_outbox() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("failed-big").unwrap();
        let ordinary_before = store
            .pending_non_rejected_chat_updates("failed-big")
            .unwrap()
            .len();
        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch("CREATE TRIGGER injected_checkpoint_failure BEFORE INSERT ON chat_outbox WHEN NEW.doc_id='failed-big' BEGIN SELECT RAISE(FAIL,'injected checkpoint failure'); END;").unwrap();

        let mut seed = 0x1234_5678_9abc_def0u64;
        let payload: String = (0..1_500_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (33 + (seed % 90) as u8) as char
            })
            .collect();
        handle
            .doc
            .doc()
            .get_map("large")
            .insert("value", payload)
            .unwrap();
        handle.doc.doc().commit();

        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(handle.publication_failed.load(Ordering::Acquire));
        assert!(
            lock(&handle.chat2_pending_local)
                .iter()
                .any(|entry| entry.kind == PendingLocalKind::Checkpoint),
            "failed checkpoint obligation must be retained for scheduler retry"
        );
        assert!(store.rejected_chat_updates("failed-big").unwrap().is_empty());

        db.execute_batch("DROP TRIGGER injected_checkpoint_failure;")
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while handle.publication_failed.load(Ordering::Acquire) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        assert!(lock(&handle.chat2_pending_local).is_empty());
        assert_eq!(
            store
                .pending_non_rejected_chat_updates("failed-big")
                .unwrap()
                .len(),
            ordinary_before,
            "checkpoint obligation must never be retried as an ordinary row"
        );
        assert_eq!(store.rejected_chat_updates("failed-big").unwrap().len(), 1);
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_relay_import_checkpoint_obligation_is_retried_by_scheduler() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("failed-relay").unwrap();
        let ordinary_before = store
            .pending_non_rejected_chat_updates("failed-relay")
            .unwrap()
            .len();
        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch("CREATE TRIGGER injected_relay_checkpoint_failure BEFORE INSERT ON chat_outbox WHEN NEW.doc_id='failed-relay' BEGIN SELECT RAISE(FAIL,'injected relay checkpoint failure'); END;").unwrap();

        let source = loro::LoroDoc::new();
        source.get_map("large").insert("value", "payload").unwrap();
        source.commit();
        let blob = source.export(loro::ExportMode::all_updates()).unwrap();
        handle.enqueue_checkpoint_obligation(&store, blob);

        assert!(handle.publication_failed.load(Ordering::Acquire));
        assert!(
            lock(&handle.chat2_pending_local)
                .iter()
                .any(|entry| entry.kind == PendingLocalKind::Checkpoint)
        );
        assert!(store.rejected_chat_updates("failed-relay").unwrap().is_empty());

        db.execute_batch("DROP TRIGGER injected_relay_checkpoint_failure;")
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while handle.publication_failed.load(Ordering::Acquire) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        assert!(lock(&handle.chat2_pending_local).is_empty());
        assert_eq!(
            store
                .pending_non_rejected_chat_updates("failed-relay")
                .unwrap()
                .len(),
            ordinary_before
        );
        assert_eq!(
            store.rejected_chat_updates("failed-relay").unwrap().len(),
            1
        );
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn multi_chunk_local_commit_persists_all_chunks_atomically_and_retries_complete_batch() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("atomic-split").unwrap();
        let baseline = store
            .pending_non_rejected_chat_updates("atomic-split")
            .unwrap()
            .len();

        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch(&format!(
            "CREATE TRIGGER fail_second_chunk BEFORE INSERT ON chat_outbox \
             WHEN NEW.doc_id='atomic-split' \
             AND (SELECT COUNT(*) FROM chat_outbox WHERE doc_id='atomic-split') >= {} \
             BEGIN SELECT RAISE(FAIL,'fail second chunk'); END;",
            baseline + 1
        ))
        .unwrap();

        let make_blob = |mut seed: u64| -> String {
            (0..450_000)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (33 + (seed % 90) as u8) as char
                })
                .collect()
        };
        let first_val = make_blob(0x1111_2222_3333_4444);
        let second_val = make_blob(0x5555_6666_7777_8888);
        let third_val = make_blob(0x9999_aaaa_bbbb_cccc);
        let map = handle.doc.doc().get_map("parts");
        map.insert("a", first_val.as_str()).unwrap();
        map.insert("b", second_val.as_str()).unwrap();
        map.insert("c", third_val.as_str()).unwrap();
        handle.doc.doc().commit();

        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert!(handle.publication_failed.load(Ordering::Acquire));
        assert_eq!(
            store
                .pending_non_rejected_chat_updates("atomic-split")
                .unwrap()
                .len(),
            baseline,
            "failed multi-chunk commit must not leave a partial subset in chat_outbox"
        );
        assert!(
            lock(&handle.chat2_pending_local).len() >= 2,
            "all chunks of the failed commit must be retained for retry"
        );

        db.execute_batch("DROP TRIGGER fail_second_chunk;").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while handle.publication_failed.load(Ordering::Acquire) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        assert!(lock(&handle.chat2_pending_local).is_empty());
        let rows = store
            .pending_non_rejected_chat_updates("atomic-split")
            .unwrap();
        assert!(rows.len() >= baseline + 2);
        let restored = loro::LoroDoc::new();
        for (_, bytes) in rows {
            assert!(bytes.len() <= zeron_sync::chat_client::MAX_PUSH_BYTES);
            restored.import(&bytes).unwrap();
        }
        let restored_map = restored.get_map("parts");
        assert_eq!(
            restored_map
                .get("a")
                .unwrap()
                .into_value()
                .unwrap()
                .into_string()
                .unwrap()
                .as_ref(),
            first_val.as_str()
        );
        assert_eq!(
            restored_map
                .get("b")
                .unwrap()
                .into_value()
                .unwrap()
                .into_string()
                .unwrap()
                .as_ref(),
            second_val.as_str()
        );
        assert_eq!(
            restored_map
                .get("c")
                .unwrap()
                .into_value()
                .unwrap()
                .into_string()
                .unwrap()
                .as_ref(),
            third_val.as_str()
        );
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn publication_failed_stays_set_while_pending_local_is_nonempty_under_frontier_retirement() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("flag-sync").unwrap();

        let cp_doc = loro::LoroDoc::new();
        cp_doc.get_text("t").insert(0, "covered-obligation").unwrap();
        cp_doc.commit();
        let cp_bytes = cp_doc.export(loro::ExportMode::all_updates()).unwrap();
        let cp_vv = cp_doc.oplog_vv();

        let db = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER fail_flag_sync BEFORE INSERT ON chat_outbox \
             WHEN NEW.doc_id='flag-sync' \
             BEGIN SELECT RAISE(FAIL, 'simulated disk error'); END;",
        )
        .unwrap();

        handle.enqueue_checkpoint_obligation(&store, cp_bytes);
        handle
            .doc
            .doc()
            .get_text("body")
            .insert(0, "failed local behind obligation")
            .unwrap();
        handle.doc.doc().commit();

        assert!(handle.publication_failed.load(Ordering::Acquire));
        assert_eq!(lock(&handle.chat2_pending_local).len(), 2);

        handle.retire_covered_rejections(&store, &cp_vv);
        assert!(
            handle.publication_failed.load(Ordering::Acquire),
            "retiring covered checkpoint must keep publication_failed set while failed local entry remains"
        );
        assert_eq!(lock(&handle.chat2_pending_local).len(), 1);

        db.execute_batch("DROP TRIGGER fail_flag_sync;").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while handle.publication_failed.load(Ordering::Acquire) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("remaining failed local entry should flush once SQLite recovers");
        assert!(lock(&handle.chat2_pending_local).is_empty());
        assert!(!store.pending_non_rejected_chat_updates("flag-sync").unwrap().is_empty());

        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn caller_and_watch_protect_the_open_to_attach_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let host = DocHost::new(
            Arc::new(DocsStore::open(dir.path()).unwrap()),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let held = host.open_local("held").unwrap();
        for i in 0..30 {
            host.open_local(&format!("other-{i}")).unwrap();
        }
        assert!(lock(&host.inner.handles).contains_key("held"));
        let watch = held.watch_messages();
        drop(held);
        for i in 30..60 {
            host.open_local(&format!("other-{i}")).unwrap();
        }
        assert!(lock(&host.inner.handles).contains_key("held"));
        drop(watch);
        host.open_local("overflow").unwrap();
        assert!(!lock(&host.inner.handles).contains_key("held"));
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn opening_many_chats_bounds_active_clients() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        for i in 0..300 {
            host.open(&format!("chat-{i}")).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let running = lock(&host.inner.handles)
            .values()
            .filter(|h| h.sync_started.load(Ordering::Acquire))
            .count();
        assert!(
            running > 0 && running <= ACTIVE_SYNC_CAP,
            "active clients: {running}"
        );
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn local_open_journals_without_starting_sync_and_reuses_the_document() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "writer".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("local").unwrap();
        handle
            .doc
            .doc()
            .get_text("body")
            .insert(0, "offline update")
            .unwrap();
        handle.doc.doc().commit();
        assert!(!handle.sync_started.load(Ordering::Acquire));
        assert!(lock(&handle.chat2).is_none());
        assert!(!store.pending_chat_updates("local").unwrap().is_empty());
        assert!(lock(&handle.chat2_pending_local).is_empty());
        let same = host.open("local").unwrap();
        assert!(Arc::ptr_eq(&handle, &same));
        assert!(handle.sync_requested.load(Ordering::Acquire));
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn local_updates_during_relay_import_wait_behind_registered_checkpoint_obligation() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "writer".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open_local("relay-import-defer").unwrap();
        for (id, _) in store.pending_chat_updates("relay-import-defer").unwrap() {
            store.acknowledge_chat_update("relay-import-defer", &id).unwrap();
        }
        assert!(store.pending_chat_updates("relay-import-defer").unwrap().is_empty());

        let guard = handle.begin_relay_import_publish(store.clone());

        let remote = loro::LoroDoc::new();
        remote.set_peer_id(777).unwrap();
        remote.get_text("body").insert(0, "oversized-prerequisite").unwrap();
        remote.commit();
        let remote_bytes = remote.export(loro::ExportMode::all_updates()).unwrap();
        handle.doc.import_with(&remote_bytes, "").unwrap();

        handle
            .doc
            .doc()
            .get_text("body")
            .insert(22, "-dependent-local")
            .unwrap();
        handle.doc.doc().commit();

        assert!(
            store.pending_chat_updates("relay-import-defer").unwrap().is_empty(),
            "dependent local row must wait until relay import registers recovery"
        );

        handle.enqueue_checkpoint_obligation(&store, remote_bytes);
        drop(guard);

        assert!(handle.has_checkpoint_barrier());
        assert!(
            store
                .pending_uploadable_chat_updates("relay-import-defer")
                .unwrap()
                .is_empty(),
            "rejected obligation must precede dependent local row in outbox"
        );
        assert_eq!(
            store.rejected_chat_updates("relay-import-defer").unwrap().len(),
            1
        );
        assert_eq!(
            store
                .pending_non_rejected_chat_updates("relay-import-defer")
                .unwrap()
                .len(),
            1
        );
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn a_chat_without_an_id_is_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "writer".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        assert!(host.open("").is_err());
        assert!(host.open_local("").is_err());
        let steer = SessionCommandPayload::Steer { prompt: "hi".into(), message_id: None };
        assert!(host.queue_command_with_transfers("", steer, Vec::new()).is_err());
        assert!(lock(&host.inner.handles).is_empty());
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn salvage_inspection_does_not_open_healthy_or_unrecoverable_chats() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        for n in 0..300 {
            let id = format!("healthy-{n}");
            let doc = SessionDoc::init(&id).unwrap();
            let entry: SessionMessageEntry = serde_json::from_value(serde_json::json!({
                "id": "message", "role": "user", "parts": [], "createdAt": 1, "deviceId": "host"
            }))
            .unwrap();
            doc.push_message(&entry).unwrap();
            store
                .save_snapshot_with_cursor(&id, &doc.export_snapshot().unwrap(), 0, 2)
                .unwrap();
            host.salvage_chat_transcript(&id).await.unwrap();
        }
        host.salvage_chat_transcript("no-recovery-source")
            .await
            .unwrap();
        assert!(lock(&host.inner.handles).is_empty());
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_a_watched_chat_keeps_its_read_cache() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            DocHostConfig { device_id: "here".into(), default_harness: HarnessId::Mock, edge: None },
        );
        let handles: Vec<_> = (0..12).map(|i| host.open(&format!("chat-{i}")).unwrap()).collect();
        for handle in &handles {
            for m in 0..100 {
                handle.write_user_message(&format!("m{m}"), &"words ".repeat(40), m).unwrap();
            }
        }
        let watch = handles[0].watch_messages();
        for handle in &handles {
            assert_eq!(handle.doc().read_entries().unwrap().len(), 100);
            handle.write_user_message("later", "a change", 500).unwrap();
            handle.publish_messages_if_watched();
            assert_eq!(handle.doc().read_entries().unwrap().len(), 101);
        }
        assert_eq!(handles[0].doc().entries_cached(), 101, "the watched chat keeps its entries");
        let watched = handles[0].doc().cached_bytes();
        assert!(watched > 100 * 240, "its entries' bytes are counted: {watched}");
        for handle in &handles[1..] {
            assert_eq!(handle.doc().entries_cached(), 0, "an unwatched chat keeps no entries");
        }
        let floor = handles[1].resident_estimate();
        assert!(handles[0].resident_estimate() >= floor + watched, "the budget counts the watched chat's cache");
        drop(watch);
        handles[0].write_user_message("after", "a change", 600).unwrap();
        handles[0].publish_messages_if_watched();
        assert_eq!(handles[0].doc().entries_cached(), 0);
        drop(handles);
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_evicted_chat_frees_its_doc_and_read_cache() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            DocHostConfig { device_id: "here".into(), default_harness: HarnessId::Mock, edge: None },
        );
        // As open() leaves another device's chat on a host with an edge: sync asked, not yet admitted.
        let read = host.open("read").unwrap();
        read.sync_requested.store(true, Ordering::Release);
        read.sync_wait_since.store(now_ms(), Ordering::Release);
        drop(read);
        let handle = host.open("big").unwrap();
        for i in 0..200 {
            handle.write_user_message(&format!("m{i}"), "words", i).unwrap();
        }
        let watch = handle.watch_messages();
        assert_eq!(handle.doc().read_entries().unwrap().len(), 200);
        assert_eq!(handle.doc().entries_cached(), 200);
        drop(watch);
        handle.write_user_message("unwatched", "words", 999).unwrap();
        handle.publish_messages_if_watched();
        assert_eq!(handle.doc().entries_cached(), 0, "an unwatched chat keeps no second copy");
        let doc = Arc::downgrade(&handle.doc_arc());
        drop(handle);
        for i in 0..WARM_DOC_CAP {
            host.open(&format!("other-{i}")).unwrap();
        }
        host.open("overflow").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                host.evict_over_budget();
                if !lock(&host.inner.handles).contains_key("big") && doc.upgrade().is_none() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the evicted chat's doc (and its read cache) is freed");
        let read = lock(&host.inner.handles).get("read").cloned();
        let read = read.expect("a copy just read stays until its sync is admitted");
        read.last_access
            .store(now_ms() - SYNC_IDLE_MS, Ordering::Relaxed);
        drop(read);
        host.open("overflow-2").unwrap();
        host.evict_over_budget();
        assert!(
            !lock(&host.inner.handles).contains_key("read"),
            "a copy nobody reads any more is evicted"
        );
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn lru_eviction_replays_unacknowledged_updates_after_reopen() {
        let _budget_guard = SYNC_TEST_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "writer".into(),
                default_harness: HarnessId::Codex,
                edge: Some(EdgeConfig::with_static_token("http://127.0.0.1:1", "test")),
            },
        );
        let handle = host.open("evicted").unwrap();
        handle
            .doc
            .doc()
            .get_text("body")
            .insert(0, "unacknowledged cleanup")
            .unwrap();
        handle.doc.doc().commit();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while lock(&handle.chat2).is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(lock(&handle.chat2).as_ref().unwrap().stats().pending_pushes > 0);
        for i in 0..WARM_DOC_CAP {
            let id = format!("other-{i}");
            store.initialize_chat_outbox(&id, &[]).unwrap();
            host.open_local(&id).unwrap();
        }

        host.stop_sync(&handle).await;
        assert!(
            !host.pinned(&handle),
            "durably queued ops need not retain the whole doc in memory"
        );
        drop(handle);
        host.open("overflow").unwrap();
        // A background pass can hold the handle for a moment, and eviction leaves a held one.
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                host.evict_over_budget();
                if !lock(&host.inner.handles).contains_key("evicted") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the stopped chat is evicted");
        let before = store.pending_chat_updates("evicted").unwrap();
        let reopened = host.open("evicted").unwrap();
        assert_eq!(
            reopened.doc.doc().get_text("body").to_string(),
            "unacknowledged cleanup"
        );
        assert_eq!(store.pending_chat_updates("evicted").unwrap(), before);
        drop(reopened);
        host.shutdown_workers().await;
    }

    #[tokio::test]
    async fn sidecar_privacy_correction_serializes_monotonically_retries_and_survives_restart() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        #[derive(Default)]
        struct ServerState {
            puts: Vec<(u64, String)>,
            fail_next_revs: std::collections::VecDeque<u64>,
            delay_first_rev: bool,
        }
        let state = Arc::new(Mutex::new(ServerState {
            puts: Vec::new(),
            fail_next_revs: std::collections::VecDeque::from([2, 3]),
            delay_first_rev: true,
        }));
        let rev1_in_flight = Arc::new(tokio::sync::Notify::new());
        let rev1_in_flight_srv = rev1_in_flight.clone();
        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let srv_state = srv_state.clone();
                let rev1_in_flight_srv = rev1_in_flight_srv.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end;
                    loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = pos + 4;
                            break;
                        }
                    }
                    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut content_len = 0usize;
                    let mut rev = 0u64;
                    for line in header_text.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                content_len = v.trim().parse().unwrap_or(0);
                            } else if k.eq_ignore_ascii_case("x-zeron-blob-rev") {
                                rev = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    while buf.len() < header_end + content_len {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body =
                        String::from_utf8_lossy(&buf[header_end..header_end + content_len])
                            .into_owned();
                    let (delay, fail) = {
                        let mut st = lock(&srv_state);
                        let delay = st.delay_first_rev && rev == 1;
                        if delay {
                            st.delay_first_rev = false;
                        }
                        let fail = st.fail_next_revs.front() == Some(&rev);
                        if fail {
                            st.fail_next_revs.pop_front();
                        }
                        (delay, fail)
                    };
                    if delay {
                        rev1_in_flight_srv.notify_one();
                        tokio::time::sleep(Duration::from_millis(80)).await;
                    }
                    if fail {
                        let _ = stream
                            .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    lock(&srv_state).puts.push((rev, body));
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let cfg = DocHostConfig {
            device_id: "host".into(),
            default_harness: HarnessId::Codex,
            edge: Some(EdgeConfig::with_static_token(
                format!("http://{addr}"),
                "test-token",
            )),
        };
        let host = DocHost::new(store.clone(), cfg.clone());

        host.upload_tool_sidecar(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "c1--sub--t1".into(),
                output: Some("initial-withheld".into()),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), rev1_in_flight.notified())
            .await
            .unwrap();
        host.upload_tool_sidecar_durable(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "c1--sub--t1".into(),
                output: Some("redacted-v2".into()),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&state).puts.len() >= 2
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            lock(&state).puts,
            vec![
                (1, "initial-withheld".to_owned()),
                (2, "redacted-v2".to_owned()),
            ],
            "initial PUT must complete before durable correction PUT, never overwriting it"
        );

        host.shutdown_workers().await;
        let rev3 = store
            .next_sidecar_rev(
                "c1/c1--sub--t1",
                "c1",
                "c1--sub--t1",
                "text/plain; charset=utf-8",
                Some(b"redacted-v3-after-restart"),
            )
            .unwrap();
        assert_eq!(rev3, 3);
        let restarted = DocHost::new(store.clone(), cfg);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&state).puts.len() >= 3
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            lock(&state).puts.last(),
            Some(&(3, "redacted-v3-after-restart".to_owned()))
        );
        restarted.shutdown_workers().await;
        srv_task.abort();
    }

    #[tokio::test]
    async fn sidecar_privacy_correction_verifies_409_supersession_and_bounds_oversized_uploads() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        #[derive(Default)]
        struct ServerState {
            attempts: Vec<(String, u64, usize, String)>,
            responses: std::collections::VecDeque<(u16, String)>,
        }

        let state = Arc::new(std::sync::Mutex::new(ServerState {
            attempts: Vec::new(),
            responses: std::collections::VecDeque::from([
                (409, r#"{"error":"concurrent_conflict"}"#.into()),
                (409, r#"{"ok":false,"stale":true,"currentRev":"1"}"#.into()),
                (200, r#"{"ok":true}"#.into()),
                (400, r#"{"error":"bad blob revision"}"#.into()),
            ]),
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = state.clone();
        let srv_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let srv_state = srv_state.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let path = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("")
                        .to_owned();
                    let content_len = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    let rev = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("x-zeron-blob-rev")
                                .then(|| v.trim().parse::<u64>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_len {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body =
                        String::from_utf8_lossy(&buf[header_end..header_end + content_len])
                            .into_owned();
                    let (status, resp_body) = {
                        let mut st = lock(&srv_state);
                        st.attempts.push((path, rev, content_len, body));
                        st.responses
                            .pop_front()
                            .unwrap_or((200, r#"{"ok":true}"#.into()))
                    };
                    let reason = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        409 => "Conflict",
                        _ => "Error",
                    };
                    let raw = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(raw.as_bytes()).await;
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Codex,
                edge: Some(EdgeConfig::with_static_token(
                    format!("http://{addr}"),
                    "test-token",
                )),
            },
        );

        host.upload_tool_sidecar_durable(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "p-conflict".into(),
                output: Some("redacted".into()),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&state).attempts.len() >= 2
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(lock(&state).attempts.len(), 2);
        assert_eq!(lock(&state).attempts[0].1, 1);
        assert_eq!(lock(&state).attempts[1].1, 1);

        let huge = "x".repeat(MAX_TOOL_SIDECAR_BYTES + 128);
        host.upload_tool_sidecar(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "c1--sub--routine-huge".into(),
                output: Some(huge.clone()),
                diff: None,
            },
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            lock(&state).attempts.len(),
            2,
            "oversized routine upload must be skipped before network/SQLite"
        );

        host.upload_tool_sidecar_durable(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "c1--sub--durable-huge".into(),
                output: Some(huge),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&state).attempts.len() >= 3
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let (_, _, tombstone_len, tombstone_body) = lock(&state).attempts[2].clone();
        assert!(tombstone_len <= 1024, "tombstone must be small: {tombstone_len}");
        let parsed: Vec<zeron_doc::SessionMessageEntry> =
            serde_json::from_str(&tombstone_body).expect("subagent tombstone must be valid entries JSON");
        assert_eq!(parsed.len(), 1);

        host.upload_tool_sidecar_durable(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "p-terminal".into(),
                output: Some("bad".into()),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&state).attempts.len() >= 4
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(
            lock(&state).attempts.len(),
            4,
            "terminal 400 must NOT retry after clearing outbox"
        );

        host.shutdown_workers().await;
        srv_task.abort();
    }

    #[tokio::test]
    async fn sidecar_privacy_correction_upgrades_prior_v13_store_and_delivers_reconciled_body() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = tempfile::tempdir().unwrap();
        {
            let _seed = DocsStore::open(dir.path()).unwrap();
        }
        {
            let conn = rusqlite::Connection::open(dir.path().join("docs.sqlite3")).unwrap();
            conn.execute_batch(
                "DROP TABLE sidecar_blobs;
                 CREATE TABLE sidecar_blobs (
                     blob_key     TEXT PRIMARY KEY,
                     chat_id      TEXT NOT NULL,
                     part_id      TEXT NOT NULL,
                     content_type TEXT NOT NULL,
                     rev          INTEGER NOT NULL,
                     pending_body BLOB
                 ) STRICT;
                 DELETE FROM schema_migrations WHERE version > 13;",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sidecar_blobs (blob_key, chat_id, part_id, content_type, rev, pending_body)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    "c1/c1--sub--legacy",
                    "c1",
                    "c1--sub--legacy",
                    "text/plain; charset=utf-8",
                    3i64,
                    &b"legacy-v13-redacted"[..],
                ],
            )
            .unwrap();
        }

        let puts = Arc::new(std::sync::Mutex::new(Vec::<(u64, String)>::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_puts = puts.clone();
        let srv_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let srv_puts = srv_puts.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let content_len = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    let rev = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("x-zeron-blob-rev")
                                .then(|| v.trim().parse::<u64>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_len {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body =
                        String::from_utf8_lossy(&buf[header_end..header_end + content_len])
                            .into_owned();
                    lock(&srv_puts).push((rev, body));
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                });
            }
        });

        let store = Arc::new(DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store.clone(),
            DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Codex,
                edge: Some(EdgeConfig::with_static_token(
                    format!("http://{addr}"),
                    "test-token",
                )),
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !lock(&puts).is_empty()
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            *lock(&puts),
            vec![(4, "legacy-v13-redacted".to_owned())],
            "upgraded legacy pending body must deliver at fresh authoritative rev 4"
        );

        host.upload_tool_sidecar_durable(
            "c1",
            zeron_doc::SidecarPayload {
                part_id: "c1--sub--legacy".into(),
                output: Some("fresh-v5-after-upgrade".into()),
                diff: None,
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if lock(&puts).len() >= 2
                    && store.list_pending_sidecar_corrections().unwrap().is_empty()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            *lock(&puts),
            vec![
                (4, "legacy-v13-redacted".to_owned()),
                (5, "fresh-v5-after-upgrade".to_owned()),
            ]
        );

        host.shutdown_workers().await;
        srv_task.abort();
    }
}

#[cfg(test)]
#[path = "doc_host_sync_tests.rs"]
mod sync_lifecycle_tests;

#[path = "doc_host_delivery.rs"]
mod remote_delivery;

#[path = "doc_host_attachments.rs"]
mod attachment_store;

