//! SessionsEngine — per-chat agent runs: dispatch, steering, interrupts, input bridging,
//! journal + broadcast fan-out, and 120ms coalesced doc streaming.
//!
//! Pragmatic port of zeron's `sessions.ts` (spec: feature-inventory §3.2):
//! - every `AgentEvent` is (a) appended to the on-disk run journal, (b) broadcast to
//!   in-process subscribers, (c) folded via `fold_event_into_parts` and diffed into the
//!   chat's `SessionDoc` through `SegmentWriter` on a coalesced `STREAM_COMMIT_MS` timer;
//! - the user message entry is pushed to the doc immediately on dispatch (id = the
//!   command's client-minted message id, so optimistic echoes never flicker);
//! - a `Steered` event splits the assistant entry at the exact boundary;
//! - recovery (interrupt or a stale journal at boot) stamps the streaming entry `aborted`.
//!
//! Scope notes: sessions are keyed by chat id (one live run per chat). Zeron's pulse
//! loop is ported as the 15s liveness heartbeat in `drive_run`; its stall watchdog is
//! deliberately NOT ported (rejected in review — agents may legitimately wait on
//! something for far longer than any timeout, and a live child IS the working signal).
//! Every dying path must instead carry its own visible error (child crash with stderr,
//! spawn failure, stream error, engine-restart recovery).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use chrono::Utc;
use futures::StreamExt;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use zeron_doc::{
    DocError, MessagePart, MessageRole, MessageStatus, STREAM_COMMIT_MS, SegmentWriter, SessionDoc,
    SessionMessageEntry, fold_event_into_parts, sanitize_tool_call,
};
use zeron_harness::{
    CancellationToken, Harness, HarnessError, RunControls, SteerMessage, TurnControl,
};
use zeron_proto::tools::ToolGroup;
use zeron_proto::{
    AccessMode, AgentEvent, AnchorRole, ApprovalAction, Chat, Compaction, DoneStatus, HarnessId, RunRequest,
    GoalPause, GoalReading, Session, SessionBranch, SessionGoal, SessionStatus, ToolCall, ToolDiff,
    UserInputAnswer, UserInputQuestion,
};

use crate::computer::runtime::ComputerRuntime;

use crate::doc_host::{ChatDocHandle, DocHost, Since};

#[path = "session_activity.rs"]
mod activity;
#[path = "thread_activity.rs"]
mod thread_activity;
pub use thread_activity::{ThreadActivities, ThreadActivity};
use crate::registry::{HarnessDescriptor, HarnessRegistry};
use crate::run_journal::RunJournal;
use crate::{EngineError, new_id, now_ms};

/// One journaled event: the durable seq plus the event, as broadcast to subscribers.
#[derive(Debug, Clone)]
pub struct JournaledEvent {
    pub seq: u64,
    pub event: AgentEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentCompact {
    pub focus: Option<String>,
    pub continue_with: Option<String>,
    #[serde(default)]
    pub after_user: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoalHost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    clear_owed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatMoveNote {
    pub move_id: String,
    #[serde(default)]
    pub continuation: Option<String>,
    #[serde(default)]
    pub after_user: Option<String>,
    #[serde(default)]
    pub moving: bool,
    #[serde(default)]
    pub sent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactQueued {
    pub replaced: bool,
    pub background_tasks: usize,
    pub running_subagents: u32,
}

/// Result of a manual context compaction — also the RPC result shape.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactOutcome {
    pub compacted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_tokens: Option<u64>,
    /// What the harness said when it compacted nothing ("Not enough messages
    /// to compact."), for the caller to surface as a notice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Outcome of a steer attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteerOutcome {
    /// Delivered into the live run's steering mailbox.
    Accepted,
    /// A live run owns the turn, but an update prevents accepting another prompt.
    DeferredByUpdate,
    /// No live steerable run — the caller should dispatch the prompt as a new turn.
    NotSteerable,
    WaitsForTurnEnd,
}

enum TurnStop {
    Stopped,
    Unsettled,
    NotStopped,
}

struct PendingInput {
    tx: oneshot::Sender<Vec<UserInputAnswer>>,
    person: bool,
    secret: bool,
    questions: Vec<UserInputQuestion>,
}

type PendingInputs = Arc<Mutex<HashMap<String, PendingInput>>>;

pub(crate) struct SecretAnswer {
    request_id: String,
    input: Option<PendingInput>,
    pending: PendingInputs,
    events: mpsc::UnboundedSender<AgentEvent>,
}

impl SecretAnswer {
    pub(crate) fn finish(mut self, status: &str) -> bool {
        let input = self.input.take().expect("finished once");
        let delivered = input
            .tx
            .send(vec![UserInputAnswer {
                question_id: SECRET_QUESTION_ID.to_owned(),
                labels: vec![status.to_owned()],
                note: None,
            }])
            .is_ok();
        let status = if delivered {
            status
        } else {
            zeron_proto::view::SecretStatus::CANCELLED
        };
        let _ = self.events.send(AgentEvent::InputResolved {
            request_id: self.request_id.clone(),
            answers: Some(vec![UserInputAnswer {
                question_id: SECRET_QUESTION_ID.to_owned(),
                labels: vec![status.to_owned()],
                note: None,
            }]),
        });
        delivered
    }
}

impl Drop for SecretAnswer {
    fn drop(&mut self) {
        if let Some(input) = self.input.take() {
            lock(&self.pending).insert(self.request_id.clone(), input);
        }
    }
}

pub(crate) const SECRET_QUESTION_ID: &str = "secret";

fn raise_allowance(run: &RunHandle, access: AccessMode, keep: Option<&str>) -> bool {
    let mut pending = lock(&run.pending_inputs);
    {
        let mut allowance = lock(&run.allowance);
        if access <= *allowance {
            return false;
        }
        *allowance = access;
    }
    answer_covered(run, &mut pending, keep, |questions| {
        zeron_harness::approval::covered(access, questions)
    });
    true
}

fn grant_for_run(run: &RunHandle, actions: Vec<ApprovalAction>, keep: &str) {
    let mut pending = lock(&run.pending_inputs);
    let grants = {
        let mut grants = lock(&run.grants);
        for action in actions {
            if !grants.contains(&action) {
                grants.push(action);
            }
        }
        grants.clone()
    };
    answer_covered(run, &mut pending, Some(keep), |questions| {
        zeron_harness::approval::granted(&grants, questions)
    });
}

fn answer_covered(
    run: &RunHandle,
    pending: &mut HashMap<String, PendingInput>,
    keep: Option<&str>,
    covers: impl Fn(&[UserInputQuestion]) -> bool,
) {
    let covered: Vec<String> = pending
        .iter()
        .filter(|(id, input)| {
            Some(id.as_str()) != keep && !input.secret && covers(&input.questions)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for request_id in covered {
        let input = pending.remove(&request_id).expect("listed above");
        let answers = zeron_harness::approval::allow_all(&input.questions);
        let _ = input.tx.send(answers.clone());
        let _ = run.engine_tx.send(AgentEvent::InputResolved {
            request_id,
            answers: Some(answers),
        });
    }
}

/// Puts a request to the person (or the lead), unless the run's allowance
/// covers it by now: then it's answered yes at once, never shown.
fn ask_person(
    pending: &PendingInputs,
    allowance: &Mutex<AccessMode>,
    grants: &Mutex<Vec<ApprovalAction>>,
    events: &mpsc::UnboundedSender<AgentEvent>,
    questions: Vec<UserInputQuestion>,
    mut tx: oneshot::Sender<Vec<UserInputAnswer>>,
) {
    let mut waiting = lock(pending);
    if zeron_harness::approval::covered(*lock(allowance), &questions)
        || zeron_harness::approval::granted(&lock(grants), &questions)
    {
        let _ = tx.send(zeron_harness::approval::allow_all(&questions));
        return;
    }
    let (answer_tx, answer_rx) = oneshot::channel();
    let request_id = new_id();
    waiting.insert(
        request_id.clone(),
        PendingInput {
            person: asks_person(&questions),
            secret: questions.iter().any(UserInputQuestion::is_secret),
            tx: answer_tx,
            questions: questions.clone(),
        },
    );
    drop(waiting);
    let _ = events.send(AgentEvent::InputRequested {
        request_id: request_id.clone(),
        questions,
    });
    let pending = pending.clone();
    let events = events.clone();
    tokio::spawn(async move {
        tokio::select! {
            // A dropped resolver stays an error for the harness, as before.
            answer = answer_rx => if let Ok(answer) = answer { let _ = tx.send(answer); },
            _ = tx.closed() => {
                lock(&pending).remove(&request_id);
                let _ = events.send(AgentEvent::InputResolved { request_id, answers: Some(Vec::new()) });
            }
        }
    });
}

pub(crate) fn asks_person(questions: &[UserInputQuestion]) -> bool {
    questions.iter().all(|q| {
        !q.is_computer()
            || matches!(&q.kind, Some(zeron_proto::UserInputKind::Consent { tool: Some(tool), .. })
                if tool == crate::computer::tools::native_browser::NAME)
    })
}

/// A harness-native session id plus the cwd it was created under. Harness
/// session stores are cwd-scoped (claude keys conversations by project
/// directory — zeron sessions.ts:563 "harness session stores are keyed by
/// cwd"), so resume is only injected for runs launched from the same cwd.
#[derive(Debug, Clone)]
struct HarnessSessionRef {
    session_id: String,
    cwd: String,
    /// The harness that minted `session_id`; `None` = not yet known (an id
    /// read from a row that predates the tag). A resume id only means
    /// something to its own harness.
    harness: Option<HarnessId>,
}

/// The configuration a live harness runtime launched with. The steering
/// mailbox carries only the prompt (and its images), so a request whose
/// launch settings differ would silently run with the old process's — it
/// must replace the runtime and resume its harness-native session instead.
/// The driver decides what "differ" means ([`Harness::same_runtime`]): a
/// replacement kills the runtime's background work, so a setting the
/// launch never reads, or the same value spelled differently by another
/// client, must never force one.
#[derive(Clone)]
struct RuntimeConfig {
    harness_id: HarnessId,
    instance_id: Option<String>,
    request: RunRequest,
    harness: Arc<dyn Harness>,
    instructions: String,
    instance: Option<zeron_proto::InstanceConfig>,
}

impl RuntimeConfig {
    fn new(
        harness_id: HarnessId,
        instance_id: Option<String>,
        request: &RunRequest,
        harness: Arc<dyn Harness>,
    ) -> Self {
        Self {
            harness_id,
            instance_id,
            request: request.clone(),
            harness,
            instructions: String::new(),
            instance: None,
        }
    }

    fn can_route(
        &self,
        harness_id: HarnessId,
        instance_id: Option<&str>,
        request: &RunRequest,
    ) -> bool {
        self.runs_on(harness_id, instance_id)
            && self.same_launch(request)
            && self.harness.same_runtime(&self.request, request)
    }

    /// How `request` reaches this runtime: `Some(false)` as is, `Some(true)`
    /// with its configuration adopted in place first
    /// ([`Harness::reconfigures_in_place`]), `None` only by replacing it.
    fn route(
        &self,
        harness_id: HarnessId,
        instance_id: Option<&str>,
        request: &RunRequest,
        instructions: &str,
        instance: Option<&zeron_proto::InstanceConfig>,
    ) -> Option<bool> {
        if (self.instructions != instructions && self.harness.launch_reads_instructions())
            || self.instance.as_ref() != instance
        {
            None
        } else if self.can_route(harness_id, instance_id, request) {
            Some(false)
        } else if self.runs_on(harness_id, instance_id)
            && self.same_launch(request)
            && self.harness.reconfigures_in_place(&self.request, request)
        {
            Some(true)
        } else {
            None
        }
    }

    fn runs_on(&self, harness_id: HarnessId, instance_id: Option<&str>) -> bool {
        self.harness_id == harness_id && self.instance_id.as_deref() == instance_id
    }

    fn same_launch(&self, request: &RunRequest) -> bool {
        self.request.access == request.access
            && self.request.computer_control == request.computer_control
    }
}

struct LiveTokenRate {
    meter: crate::token_rate::TokenRate,
    tx: watch::Sender<Option<u32>>,
    sent_at: Option<std::time::Instant>,
}

impl LiveTokenRate {
    fn new() -> Self {
        Self {
            meter: crate::token_rate::TokenRate::new(),
            tx: watch::channel(None).0,
            sent_at: None,
        }
    }
}

/// A run's live voice calls. They hold its idle reaper off, and each hang-up
/// wakes the reaper to restart its window from there.
#[derive(Default)]
pub(crate) struct VoiceActivity {
    calls: std::sync::atomic::AtomicUsize,
    ended: tokio::sync::Notify,
}
impl VoiceActivity {
    pub(crate) fn live(&self) -> bool {
        self.calls.load(std::sync::atomic::Ordering::Acquire) > 0
    }
    /// A live call until the returned guard drops.
    pub(crate) fn call(self: &Arc<Self>) -> VoiceCall {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        VoiceCall(self.clone())
    }
}
pub(crate) struct VoiceCall(Arc<VoiceActivity>);
impl Drop for VoiceCall {
    fn drop(&mut self) {
        self.0
            .calls
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        // A stored permit: the reaper hears it even while busy elsewhere.
        self.0.ended.notify_one();
    }
}

struct RunHandle {
    voice: Option<zeron_harness::codex::realtime::RealtimeHandle>,
    voice_active: Arc<VoiceActivity>,
    run_id: String,
    steerable: bool,
    runtime_config: RuntimeConfig,
    steer_tx: mpsc::Sender<SteerMessage>,
    /// Harness-level cancellation (protocol interrupt + child teardown).
    interrupt_token: CancellationToken,
    /// Turn-level stop + the runtime's background-work report. Used for
    /// stopping a turn when the driver [`Harness::stops_turn_in_place`].
    turn: TurnControl,
    stops_turn_in_place: bool,
    /// An explicit steer arriving while a tool call is open stops the turn
    /// in place first ([`Harness::steer_stops_tool`]).
    steer_stops_tool: bool,
    /// Tool calls of the turn in flight that have not returned yet (a
    /// command running, a wait), kept by the run task.
    open_tools: Arc<std::sync::atomic::AtomicUsize>,
    /// A steer is stopping this turn ([`SessionsEngine::steer_now`]): the
    /// steers the stop cancels go to `redeliver` instead of being dropped.
    redeliver_on_stop: Arc<std::sync::atomic::AtomicBool>,
    redeliver: Arc<Mutex<Vec<RoutedSteer>>>,
    /// The harness stream is open. Before that there is no runtime to keep:
    /// a stop tears the pending start down instead.
    started: Arc<std::sync::atomic::AtomicBool>,
    /// Engine-level cancel: arms the run task's grace deadline so a harness that
    /// ignores its token can never strand the run.
    cancel: watch::Sender<bool>,
    engine_tx: mpsc::UnboundedSender<AgentEvent>,
    pending_inputs: PendingInputs,
    allowance: Arc<Mutex<AccessMode>>,
    grants: Arc<Mutex<Vec<ApprovalAction>>>,
    /// Requests the Auto check allowed, recorded as asked and answered.
    auto_answered: Arc<Mutex<HashSet<String>>>,
    /// `ask_user` questions whose call gave up waiting: open past the turn, for an answer that resumes the chat.
    lapsed_inputs: Arc<Mutex<HashMap<String, Vec<UserInputQuestion>>>>,
    /// Steers accepted into the mailbox but not yet confirmed by a `Steered`
    /// event — the at-least-once ledger. A run can die with accepted steers
    /// still in its mailbox (idle reaper vs. a routed send; a mid-turn error
    /// discarding queued boundary steers): the run task drains this at exit
    /// and re-dispatches each entry as a fresh turn, so an accepted message
    /// can never silently evaporate from a transcript that shows it as sent.
    routed_steers: Arc<Mutex<std::collections::VecDeque<RoutedSteer>>>,
    /// This runtime's provider session holds the fork's copied history (a
    /// side chat's bootstrap went out on its run or on one of its steers).
    fork_history_sent: Arc<std::sync::atomic::AtomicBool>,
    computer: Arc<RunComputer>,
    /// Stop one live background task of this run (see `RunControls::stop_tasks`).
    stop_tx: mpsc::UnboundedSender<String>,
    /// The MCP call never carries the harness tool id, so the part is matched by task text.
    delegate_binds: Arc<Mutex<Vec<(String, String)>>>,
    /// Published pages awaiting their tool part, keyed by the agent's html.
    html_binds: Arc<Mutex<Vec<(String, zeron_proto::html_render::HtmlRenderRef)>>>,
    /// The user stopped this runtime: it is being torn down and takes no
    /// more prompts. Flipped under the ledger lock, so every accepted steer
    /// is unambiguously before the stop (cancelled with it) or after it
    /// (re-dispatched to a fresh runtime — never lost).
    retiring: Arc<std::sync::atomic::AtomicBool>,
    compaction: Arc<Mutex<Option<QueuedCompaction>>>,
    /// The turn was working when the engine's shutdown began, and no Stop
    /// has claimed it since: if the shutdown is what ends it, the next boot
    /// picks it back up (see [`Inner::mark_shutdown_cut`]).
    shutdown_cut: std::sync::atomic::AtomicBool,
    /// The credential the run started with (a Cloud device's broker; `None`
    /// elsewhere): a parked session whose account has since changed is
    /// replaced before its next turn.
    credential: Option<String>,
    /// The CLI binary the runtime was launched from ([`binary_identity`]): a
    /// parked session whose CLI was since updated in place (by its own
    /// auto-updater or by hand) is replaced before its next turn.
    binary: Option<String>,
    /// Launched without the provider's own subagents (Settings → Providers):
    /// a parked session whose setting has since flipped is replaced before
    /// its next turn.
    side_chats_only: bool,
    /// Launched with Code Mode enabled (Settings → Providers): a parked
    /// session whose setting has since flipped is replaced before its next
    /// turn.
    code_mode: bool,
    /// Launched with only Zeron's MCP servers (Settings → Providers): its
    /// MCP servers are fixed at launch, so a parked session whose setting
    /// has since flipped is replaced before its next turn.
    zeron_mcp_only: bool,
    /// How it was told to delegate (Settings → General): its tools and what
    /// they say are fixed at launch, so a parked session whose setting has
    /// since flipped is replaced before its next turn.
    delegation: zeron_mcp::Delegation,
    /// Fingerprint of direct `extra_mcp` servers stamped at launch (plugin
    /// native MCP servers or `ZERON_DIRECT_MCP=1` servers). Pooled external
    /// MCP servers update live in `McpClientPool` without restarting sessions.
    /// Digest of the actual stamped `extra_mcp` servers (including stdio env,
    /// excluding ephemeral per-run grant tokens).
    extra_mcp_key: [u8; 32],
    /// How Zeron's own tools were attached at launch (CLI-only, 2-tool compact
    /// bridge for sandboxed Codex, or legacy 58-tool MCP server).
    tools_mode: ZeronToolsMode,
}

/// How Zeron's own tools (and pooled external MCP servers) reach an agent run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZeronToolsMode {
    /// Neither the HTTP MCP endpoint nor a legacy IPC port is serving.
    None,
    /// Pure CLI-first default (`request.mcp = None`): run-scoped
    /// `ZERON_RUN_FILE` (`0600` JSON with loopback URL + chat bearer) plus
    /// compact ~150-token `system_instructions`. Zero MCP server connections
    /// and zero 58-tool schema injection.
    CliOnly,
    /// 2-tool compact MCP bridge (`zeron_discover` + `zeron_call`, ~850 B) for
    /// sandboxed Codex runs (`access != FullAccess`), where macOS Seatbelt
    /// blocks loopback TCP from the shell tool.
    CompactBridge,
    /// Legacy full 58-tool MCP server (`ZERON_LEGACY_MCP=1`, or stdio-only
    /// engine setups with `ipc_port` set and no HTTP `mcp_endpoint`).
    LegacyMcp,
}

/// Host-stamped Zeron tool configuration for one run or warm start.
pub(super) struct ZeronToolsSetup {
    pub(super) mode: ZeronToolsMode,
    pub(super) mcp: Option<zeron_proto::McpServer>,
    pub(super) grant: Option<zeron_mcp::http::Grant>,
    pub(super) run_file: Option<std::path::PathBuf>,
    pub(super) include_managed_external_mcp: bool,
    pub(super) system_instructions: Option<String>,
    pub(super) disable_native_subagents: bool,
}

/// Compute a deterministic SHA-256 digest of the exact `extra_mcp` servers
/// stamped onto a launch (including transport, stable identity, command/URL,
/// args, non-auth HTTP headers, and all stdio environment variables while
/// excluding ephemeral per-run grant tokens). Never logged raw.
pub(super) fn extra_mcp_digest(servers: &[zeron_proto::McpServer]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut ordered: Vec<&zeron_proto::McpServer> = servers.iter().collect();
    ordered.sort_by(|a, b| a.name.cmp(&b.name));
    let mut h = Sha256::new();
    let feed_str = |h: &mut Sha256, s: &str| {
        h.update((s.len() as u64).to_le_bytes());
        h.update(s.as_bytes());
    };
    h.update((ordered.len() as u64).to_le_bytes());
    for s in ordered {
        feed_str(&mut h, &s.name);
        feed_str(&mut h, &s.command);
        h.update((s.args.len() as u64).to_le_bytes());
        for a in &s.args {
            feed_str(&mut h, a);
        }
        if let Some(http) = &s.http {
            h.update([1u8]);
            feed_str(&mut h, &http.url);
            let mut hdrs: Vec<(&String, &String)> = http
                .headers
                .iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("authorization"))
                .collect();
            hdrs.sort_by(|a, b| a.0.cmp(b.0));
            h.update((hdrs.len() as u64).to_le_bytes());
            for (k, v) in hdrs {
                feed_str(&mut h, k);
                feed_str(&mut h, v);
            }
        } else {
            h.update([0u8]);
        }
        let env_filtered: Vec<(&String, &String)> = s
            .env
            .iter()
            .filter(|(k, _)| {
                k.as_str() != zeron_proto::McpServer::TOKEN_ENV
                    && k.as_str() != zeron_proto::McpServer::TOKEN_FILE_ENV
                    && k.as_str() != zeron_proto::McpServer::RUN_FILE_ENV
            })
            .collect();
        h.update((env_filtered.len() as u64).to_le_bytes());
        for (k, v) in env_filtered {
            feed_str(&mut h, k);
            feed_str(&mut h, v);
        }
    }
    h.finalize().into()
}

/// Opt-in legacy escape hatch: when `ZERON_LEGACY_MCP=1` (or `true`), stamp
/// Zeron's full 58-tool MCP server into `RunRequest::mcp` instead of using
/// CLI-first mode (`ZERON_RUN_FILE` + `zeron tool …` / `zeron mcp …`).
fn legacy_mcp_enabled() -> bool {
    std::env::var("ZERON_LEGACY_MCP")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Opt-in legacy escape hatch: when `ZERON_DIRECT_MCP=1` (or `true`), stamp
/// managed external MCP servers directly into `RunRequest::extra_mcp` instead
/// of serving them exclusively through the engine-hosted `McpClientPool`
/// (`zeron mcp …` CLI + `mcp_tools`/`mcp_call`).
fn direct_mcp_enabled() -> bool {
    std::env::var("ZERON_DIRECT_MCP")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Which CLI binary a run of `harness` launches now: its real path, size and
/// modification time. `None` when the harness has no CLI or it can't be found.
fn binary_identity(harness: &dyn Harness) -> Option<String> {
    let path = std::fs::canonicalize(harness.executable_path()?).ok()?;
    let metadata = path.metadata().ok()?;
    Some(format!(
        "{}:{:?}:{}",
        path.display(),
        metadata.modified().ok(),
        metadata.len()
    ))
}

#[derive(Debug, Clone, Copy, Default)]
struct ContextReading {
    tokens: u64,
    baseline: u64,
    window: Option<u64>,
    /// The highest ask stop this reading has reached (`model_options::ask_stop`).
    stop: Option<u64>,
}

impl ContextReading {
    fn line(&self) -> String {
        match self.window.filter(|window| *window > 0) {
            Some(window) => format!(
                "Context {} of {} ({}%)",
                format_tokens(self.tokens),
                format_tokens(window),
                self.tokens * 100 / window
            ),
            None => format!("Context {}", format_tokens(self.tokens)),
        }
    }

    fn past_floor(&self, nudge: u64) -> bool {
        zeron_proto::stats_view::reminder_floor(nudge, self.baseline.min(self.tokens), self.window)
            .is_some_and(|floor| self.tokens >= floor)
    }
}

#[derive(Clone)]
struct CompactionNote {
    label: &'static str,
    started: Option<std::time::Instant>,
    focus: Option<String>,
}

struct QueuedCompaction {
    note: CompactionNote,
    started: bool,
    compacted: Option<(Option<u64>, Option<u64>)>,
    done: oneshot::Sender<CompactionDrain>,
}

impl QueuedCompaction {
    fn finish(self, result: Option<String>, failure: Option<String>) {
        let _ = self.done.send(CompactionDrain {
            compacted: self.compacted,
            result,
            failure,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerRun {
    pub run_id: String,
    pub turn_id: Option<String>,
    pub access: AccessMode,
    pub run_computer_control: bool,
    pub turn_computer_control: bool,
    pub turn_desktop_revoked: bool,
    pub turn_stopped_apps: Vec<ComputerStoppedApp>,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerStoppedApp {
    pub key: Option<String>,
    pub name: String,
}

impl ComputerStoppedApp {
    pub fn matches(&self, key: Option<&str>, name: Option<&str>) -> bool {
        (self.key.is_some() && self.key.as_deref() == key)
            || name.is_some_and(|name| name.trim().eq_ignore_ascii_case(self.name.trim()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComputerTurnForeground {
    pub declined: bool,
    pub apps: Vec<String>,
}

#[derive(Debug, Clone)]
struct TurnMark {
    id: String,
    computer_control: bool,
    desktop_revoked: bool,
    stopped_apps: Vec<ComputerStoppedApp>,
    foreground: ComputerTurnForeground,
}

struct RunComputer {
    secret: String,
    revoked: AtomicBool,
    turn: Mutex<Option<TurnMark>>,
    ended: Mutex<Option<TurnMark>>,
}

impl RunComputer {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            secret: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
            revoked: AtomicBool::new(false),
            turn: Mutex::new(None),
            ended: Mutex::new(None),
        })
    }

    fn accepts(&self, secret: &str) -> bool {
        !self.revoked.load(Ordering::Acquire) && secrets_match(&self.secret, secret)
    }

    fn begin_turn(&self, id: &str, computer_control: bool) {
        let mut turn = lock(&self.turn);
        let resumed = turn
            .take()
            .or_else(|| lock(&self.ended).take())
            .filter(|previous| previous.id == id);
        *turn = Some(TurnMark {
            id: id.to_owned(),
            computer_control,
            desktop_revoked: resumed.as_ref().is_some_and(|mark| mark.desktop_revoked),
            stopped_apps: resumed
                .as_ref()
                .map(|mark| mark.stopped_apps.clone())
                .unwrap_or_default(),
            foreground: resumed.map(|mark| mark.foreground).unwrap_or_default(),
        });
    }

    fn revoke_turn(&self) -> Option<String> {
        let mut turn = lock(&self.turn);
        let turn = turn.as_mut().filter(|turn| !turn.desktop_revoked)?;
        turn.desktop_revoked = true;
        Some(turn.id.clone())
    }

    fn stop_app(&self, app: ComputerStoppedApp) -> Option<String> {
        let mut turn = lock(&self.turn);
        let turn = turn.as_mut()?;
        if !turn.stopped_apps.contains(&app) {
            turn.stopped_apps.push(app);
        }
        Some(turn.id.clone())
    }

    fn answer_foreground(&self, turn_id: Option<&str>, app: Option<&str>, granted: bool) -> bool {
        let mut turn = lock(&self.turn);
        let Some(turn) = turn
            .as_mut()
            .filter(|turn| turn_id.is_none_or(|id| id == turn.id))
        else {
            return false;
        };
        let foreground = &mut turn.foreground;
        match app {
            _ if !granted => foreground.declined = true,
            Some(app) if !foreground.apps.iter().any(|granted| granted == app) => {
                foreground.apps.push(app.to_owned());
            }
            _ => {}
        }
        true
    }

    fn end_turn(&self) -> Option<String> {
        let ended = lock(&self.turn).take();
        let id = ended.as_ref().map(|turn| turn.id.clone());
        *lock(&self.ended) = ended;
        id
    }

    fn turn(&self) -> Option<TurnMark> {
        lock(&self.turn).clone()
    }
}

fn secrets_match(expected: &str, given: &str) -> bool {
    expected.len() == given.len()
        && expected
            .bytes()
            .zip(given.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

enum RunMode {
    Turn {
        steerable: bool,
        credential: Option<String>,
        binary: Option<String>,
        side_chats_only: bool,
        code_mode: bool,
        zeron_mcp_only: bool,
        delegation: zeron_mcp::Delegation,
    },
    Compaction,
}

struct RunSetup {
    handle: RunHandle,
    controls: RunControls,
    engine_rx: mpsc::UnboundedReceiver<AgentEvent>,
    cancel_rx: watch::Receiver<bool>,
}

impl RunSetup {
    fn new(
        harness_id: HarnessId,
        instance_id: Option<String>,
        harness: Arc<dyn Harness>,
        request: &RunRequest,
        mode: RunMode,
        review: Option<crate::auto_review::Review>,
    ) -> Self {
        let (
            steerable,
            accepts_input,
            capacity,
            credential,
            binary,
            side_chats_only,
            code_mode,
            zeron_mcp_only,
            delegation,
        ) = match mode {
            RunMode::Turn {
                steerable,
                credential,
                binary,
                side_chats_only,
                code_mode,
                zeron_mcp_only,
                delegation,
            } => (
                steerable,
                true,
                32,
                credential,
                binary,
                side_chats_only,
                code_mode,
                zeron_mcp_only,
                delegation,
            ),
            RunMode::Compaction => (
                false,
                false,
                1,
                None,
                None,
                false,
                false,
                false,
                zeron_mcp::Delegation::Off,
            ),
        };
        let (steer_tx, steer_rx) = mpsc::channel(capacity);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (engine_tx, engine_rx) = mpsc::unbounded_channel();
        let pending_inputs: PendingInputs = Arc::new(Mutex::new(HashMap::new()));
        let pending = pending_inputs.clone();
        let allowance = Arc::new(Mutex::new(request.access));
        let live_allowance = allowance.clone();
        let grants: Arc<Mutex<Vec<ApprovalAction>>> = Arc::default();
        let live_grants = grants.clone();
        let auto_answered: Arc<Mutex<HashSet<String>>> = Arc::default();
        let answered_by_auto = auto_answered.clone();
        let events = engine_tx.clone();
        let interrupt_token = CancellationToken::new();
        let turn = TurnControl::default();
        let (stop_tx, stop_rx) = mpsc::unbounded_channel();
        let voice = (harness_id == HarnessId::Codex && accepts_input)
            .then(zeron_harness::codex::realtime::channel);
        let (voice, realtime) = match voice {
            Some((handle, realtime, _events)) => (Some(handle), Some(realtime)),
            None => (None, None),
        };
        let controls = RunControls {
            realtime,
            execution_lease: None,
            request_input: Box::new(move |questions: Vec<UserInputQuestion>| {
                let (tx, rx) = oneshot::channel();
                if !accepts_input {
                    let _ = tx.send(Vec::new());
                    return rx;
                }
                // An Auto run's approval goes to its check first; what the
                // check doesn't allow, in time, comes to the person.
                let reviewed = review.clone().filter(|_| {
                    let allowance = *lock(&live_allowance);
                    allowance == AccessMode::AutoReview
                        && !zeron_harness::approval::covered(allowance, &questions)
                        && !zeron_harness::approval::granted(&lock(&live_grants), &questions)
                        && zeron_harness::approval::covered(AccessMode::FullAccess, &questions)
                });
                let Some(review) = reviewed else {
                    ask_person(&pending, &live_allowance, &live_grants, &events, questions, tx);
                    return rx;
                };
                let (pending, allowance, grants, events) = (
                    pending.clone(),
                    live_allowance.clone(),
                    live_grants.clone(),
                    events.clone(),
                );
                let answered_by_auto = answered_by_auto.clone();
                tokio::spawn(async move {
                    if review(questions.clone()).await {
                        let request_id = new_id();
                        lock(&answered_by_auto).insert(request_id.clone());
                        let _ = tx.send(zeron_harness::approval::allow_all(&questions));
                        let answers = zeron_harness::approval::allow_all_by_auto(&questions);
                        let _ = events.send(AgentEvent::InputRequested {
                            request_id: request_id.clone(),
                            questions,
                        });
                        let _ = events.send(AgentEvent::InputResolved {
                            request_id,
                            answers: Some(answers),
                        });
                    } else {
                        ask_person(&pending, &allowance, &grants, &events, questions, tx);
                    }
                });
                rx
            }),
            steering: steer_rx,
            interrupt: interrupt_token.clone(),
            hook_command: None,
            stop_tasks: Some(stop_rx),
            turn: turn.clone(),
        };
        Self {
            handle: RunHandle {
                voice,
                voice_active: Arc::new(VoiceActivity::default()),
                run_id: new_id(),
                steerable,
                stops_turn_in_place: steerable && harness.stops_turn_in_place(),
                steer_stops_tool: steerable
                    && harness.stops_turn_in_place()
                    && harness.steer_stops_tool(),
                open_tools: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                redeliver_on_stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                redeliver: Arc::new(Mutex::new(Vec::new())),
                runtime_config: RuntimeConfig::new(harness_id, instance_id, request, harness),
                steer_tx,
                interrupt_token,
                turn,
                started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                cancel: cancel_tx,
                engine_tx,
                pending_inputs,
                allowance,
                grants,
                auto_answered,
                lapsed_inputs: Arc::default(),
                routed_steers: Arc::new(Mutex::new(std::collections::VecDeque::new())),
                fork_history_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                computer: RunComputer::new(),
                stop_tx,
                delegate_binds: Arc::new(Mutex::new(Vec::new())),
                html_binds: Arc::new(Mutex::new(Vec::new())),
                retiring: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                compaction: Arc::new(Mutex::new(None)),
                shutdown_cut: std::sync::atomic::AtomicBool::new(false),
                credential,
                binary,
                side_chats_only,
                code_mode,
                zeron_mcp_only,
                delegation,
                extra_mcp_key: [0; 32],
                tools_mode: ZeronToolsMode::None,
            },
            controls,
            engine_rx,
            cancel_rx,
        }
    }
}

/// One accepted-but-unconfirmed steer: enough to re-dispatch it verbatim.
#[derive(Debug, Clone)]
struct RoutedSteer {
    prompt: String,
    message_id: String,
    attachments: Vec<String>,
    computer_control: bool,
    /// The delivered text carried the fork's copied history: its delivery
    /// is recorded only when the runtime confirms consuming it (`Steered`).
    /// An orphan re-dispatches the bare prompt, still owing the history.
    fork_history: bool,
    /// Accepted after the user's Stop began tearing the runtime down: the
    /// Stop did not cancel it, so the message still runs.
    after_stop: bool,
    /// The run configuration it was sent with, images included: an orphan
    /// re-dispatches exactly this, not whatever the chat's latest request
    /// became. `None` when the chat had no recorded request.
    request: Option<Box<RunRequest>>,
}

/// A turn the engine cut off (a crash or its own shutdown), on its way back
/// to the provider as a fresh dispatch of the same user message.
#[derive(Debug, Clone)]
struct Revival {
    message_id: String,
    /// Sent instead of the original prompt when the resumed provider session
    /// already holds that prompt and part of the work on it.
    continuation: Option<String>,
}

struct Inner {
    voice: crate::voice::VoiceManager,
    device_id: String,
    /// Per chat: the background processes its runtime runs (as it last
    /// said), and the background commands its agent started with Zeron's
    /// `run_command`, here or on another device. Its session row shows both.
    runtime_tasks: Mutex<HashMap<String, Vec<zeron_proto::BackgroundTask>>>,
    command_tasks: Mutex<HashMap<String, Vec<crate::commands::CommandTask>>>,
    /// The engine is shutting down: dying runs re-dispatch nothing.
    shutting_down: std::sync::atomic::AtomicBool,
    /// A shutdown marks the turns it cuts off for pick-up on the next boot
    /// (cleared by [`SessionsEngine::forgo_revival`]).
    revive_after_shutdown: std::sync::atomic::AtomicBool,
    /// Per chat: the recovery re-dispatch on its way (see
    /// [`SessionsEngine::recover_stale`]), claimed by its message's dispatch.
    revivals: Mutex<HashMap<String, Revival>>,
    /// Chats whose revival hasn't returned from its dispatch yet.
    revivals_starting: Mutex<std::collections::HashSet<String>>,
    /// Per chat: messages a Stop cancelled while they were still on their
    /// way (see [`SessionsEngine::cancel_sent_messages`]).
    cancelled_sends: Mutex<HashMap<String, std::collections::HashSet<String>>>,
    /// Per chat: how many Stops the user has sent, counted before each one
    /// looks for the run to stop. A retry re-dispatching a failed start
    /// compares it with the count its run started under: a Stop that landed
    /// while no run was live (between the failed run and its retry) found
    /// nothing to stop, and still ends the turn.
    user_stops: Mutex<HashMap<String, u64>>,
    /// Where this engine publishes its IPC bearer (`{data_dir}/ipc-token`),
    /// handed to the injected `zeron mcp` as a PATH, never the token itself.
    ipc_token_file: Mutex<Option<std::path::PathBuf>>,
    /// Per chat: who has its transcript open now, and when the last left.
    viewers: Arc<Viewers>,
    journal: Arc<RunJournal>,
    registry: Arc<HarnessRegistry>,
    /// Loopback IPC port this engine serves, once known (0 = not serving):
    /// what the injected `zeron mcp` server dials back into.
    ipc_port: std::sync::atomic::AtomicU16,
    /// Rung as the port is recorded: what a run revived on boot, while the
    /// engine is still being assembled, waits on ([`SessionsEngine::ipc_port_ready`]).
    ipc_ready: tokio::sync::Notify,
    /// This engine will serve one ([`expect_ipc_port`]): every run started
    /// before it does waits for it, not only one revived on boot.
    ipc_expected: std::sync::atomic::AtomicBool,
    /// Set when this engine will serve no port at all
    /// ([`SessionsEngine::set_no_ipc_port`]): that wait ends at once.
    ipc_none: std::sync::atomic::AtomicBool,
    /// The engine's own agent MCP endpoint ([`SessionsEngine::serve_mcp_endpoint`]):
    /// runs get a token for it instead of a `zeron mcp` process.
    mcp_endpoint: Mutex<Option<Arc<zeron_mcp::http::McpHttpServer>>>,
    /// Set-once (first wins), cleared on runtime retirement: sessions and
    /// doc-host reference each other through Arcs, so this back-edge must be
    /// severable for a replaced engine graph to drop.
    doc_host: Mutex<Option<DocHost>>,
    /// chat_id → live run.
    runs: Mutex<HashMap<String, RunHandle>>,
    /// chat_id → broadcast hub (retained across runs so subscribers survive turns).
    hubs: Mutex<HashMap<String, broadcast::Sender<JournaledEvent>>>,
    token_rates: Mutex<HashMap<String, LiveTokenRate>>,
    statuses: Mutex<HashMap<String, Session>>,
    sessions_tx: watch::Sender<Vec<Session>>,
    /// View-only projection. Native control and completion receipts continue
    /// to read `statuses`; terminal activity is merged at this boundary.
    activity_tx: OnceLock<watch::Sender<Vec<Session>>>,
    activity_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    thread_activity: watch::Sender<ThreadActivities>,
    /// Last dispatched request per chat — the steer→new-turn fallback re-derives its
    /// run config from this (chat config rows land with the workspace doc in M4).
    last_requests: Mutex<HashMap<String, RunRequest>>,
    /// Harness-native session ids per chat (resume continuity across turns) —
    /// the live-process cache over the durable copy on the workspace chat row
    /// (zeron kept the same pair on `chats.harness_session_id`). An empty
    /// session id is the "do not resume" tombstone after a rejected resume.
    harness_sessions: Mutex<HashMap<String, HarnessSessionRef>>,
    /// Chats whose next run must branch the resumed harness session (fork
    /// and rewind). The durable copy is a `BranchPending` journal record
    /// newer than the chat's last `SessionStarted`; the run that applies it
    /// retires both through its own `SessionStarted`.
    pending_branches: Mutex<HashMap<String, Option<SessionBranch>>>,
    memory_folders: Mutex<HashMap<String, (String, Option<String>)>>,
    goal_caps_unheld: Mutex<HashSet<String>>,
    relays: Mutex<relays::Relays>,
    goal_hosts: Mutex<HashMap<String, GoalHost>>,
    forked_at: Mutex<HashMap<String, Option<String>>>,
    sidechat_contexts: Mutex<HashMap<String, SidechatContext>>,
    /// Chats with a compaction in flight — one per chat, and the reservation
    /// is taken before the run slot so two RPCs can never both pass the check.
    compacting: Mutex<std::collections::HashSet<String>>,
    /// Chats whose last compaction timed out. A retry is refused until the
    /// chat completes a real turn (t3code `timedOutNativeCompactions`): the
    /// harness may still be compacting behind the timeout.
    compaction_timed_out: Mutex<std::collections::HashSet<String>>,
    agent_compacts: Mutex<HashMap<String, AgentCompact>>,
    chat_moves: Mutex<HashMap<String, ChatMoveNote>>,
    chat_moves_resumed: std::sync::atomic::AtomicBool,
    mission_turns: Mutex<HashMap<String, String>>,
    /// Skips one reminder so a summary still over the floor cannot re-compact on its own continuation.
    agent_compacted: Mutex<std::collections::HashSet<String>>,
    compact_owed: Mutex<HashMap<String, String>>,
    compacted_owed: Mutex<HashMap<String, String>>,
    work_tree_owed: Mutex<HashMap<String, String>>,
    restart_owed: Mutex<HashMap<String, String>>,
    /// Holds `reach_ask_stop`'s read and write of a chat doc's ask record as one step.
    ask_stops: Mutex<()>,
    /// Chats `recover_stale` is re-dispatching: their Idle + aborted reply is not an ending.
    reviving: Mutex<std::collections::HashSet<String>>,
    /// Per chat: session ids the provider said it no longer has. Never
    /// resumed again from any source — the per-provider record a switched
    /// chat keeps would otherwise hand the dead id straight back — until a
    /// new session replaces them (in memory only, like the tombstone).
    rejected_resumes: Mutex<HashMap<String, std::collections::HashSet<String>>>,
    /// Chats whose next run starts over after a rejected resume, owed a
    /// notice in the transcript that the earlier session is gone.
    fresh_start_notices: Mutex<std::collections::HashSet<String>>,
    /// Auto-titler for untitled chats (wired at engine assembly; absent in bare tests).
    titles: OnceLock<crate::titles::TitleGenerator>,
    predictions: Arc<crate::predictions::Predictions>,
    generated_images: OnceLock<(crate::uploads::Uploads, std::path::PathBuf)>,
    provider_instances: OnceLock<crate::provider_instances::ProviderInstancesStore>,
    /// [`crate::Repos::scratch_root`]; bare tests fall back to
    /// `~/.zeron/scratch`.
    scratch_root: OnceLock<std::path::PathBuf>,
    /// Fired with `(chat_id, cwd)` when a user prompt starts a turn (fresh
    /// dispatch or accepted steer) — the diff sync snapshots the checkout tree
    /// for the Changes pane's "Latest turn" scope. Absent in bare tests.
    turn_listener: OnceLock<TurnListener>,
    work_trees: OnceLock<crate::work_trees::WorkTrees>,
    computer: Mutex<Option<Arc<ComputerRuntime>>>,
    device_hub: Mutex<Option<Arc<crate::device_hub::DeviceHub>>>,
    resume_schedule: OnceLock<crate::resume_schedule::ResumeSchedule>,
    quota: Arc<crate::routing::quota::QuotaBook>,
    /// Plugins whose native MCP servers local runs get (absent in bare tests).
    plugins: OnceLock<crate::plugins::Plugins>,
    /// Managed external MCP servers (Vault + local) stamped into runs and served
    /// through the loopback MCP Gateway (absent in bare tests).
    mcp_servers: OnceLock<Arc<crate::mcp_servers::McpServers>>,
    /// New chats' warm starts, by the id the chat will be created with
    /// ([`warm_start`]).
    warm: Mutex<HashMap<String, warm_start::WarmStart>>,
    /// Their leases (open, typed) when a test sets them.
    warm_leases: Mutex<Option<(std::time::Duration, std::time::Duration)>>,
    /// What its chats delegated to their children ([`crate::delegation`];
    /// absent in bare tests), and whether they do so in the background.
    delegations: OnceLock<crate::delegation::Delegations>,
    async_delegation: OnceLock<Arc<crate::orchestration::AsyncDelegation>>,
    /// Ends held back while a chat waits on what it delegated: the marker and
    /// outcome its turn would have marked, and when it ended. A turn starting
    /// supersedes one; the last result reaching nobody releases it.
    held_ends: Mutex<HashMap<String, HeldEnd>>,
    /// Chats whose turn this engine's stop cut off (or the last one's did)
    /// and a start picks back up: their rows' outcome says so
    /// ([`zeron_proto::NativeTurnOutcome::resumes`]).
    resuming: Mutex<std::collections::HashSet<String>>,
    /// What each chat's own runtime waits on ([`ParkedWait`]), which its row
    /// shows together with what it delegated.
    runtime_waits: Mutex<HashMap<String, zeron_proto::SessionWaiting>>,
    /// Whether `ensure_cli_shim` installed a usable `zeron` executable on PATH
    /// (`CliOnly` mode requires both a verified shim and a verified run file).
    cli_shim_ready: std::sync::atomic::AtomicBool,
    /// Per-chat blocking-wait state keyed by authenticated wait call IDs
    /// (entered/exited strictly via `BlockingWaitGuard` on authenticated MCP
    /// dispatch). Parsed shell text never sets operational `blocked_on_wait`.
    wait_state: Mutex<HashMap<String, ChatWaitState>>,
    /// Per-chat, per-grant authenticated CLI tool dispatches observed during the
    /// active run, with an explicit per-grant overflow flag so dropping past the
    /// cap never silently loses privacy attribution evidence.
    auth_dispatches: Mutex<HashMap<String, HashMap<Option<u64>, GrantDispatchBuffer>>>,
    /// Per-chat event-driven wakeup notified when an authenticated CLI dispatch
    /// lands so `drive_run` (even while parked between turns) can immediately
    /// drain dispatches and redact persisted doc parts without polling.
    dispatch_wakes: Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
}

#[derive(Debug, Clone)]
struct ObservedCliDispatch {
    dispatch: zeron_mcp::AuthenticatedToolDispatch,
}

#[derive(Debug, Default)]
struct GrantDispatchBuffer {
    dispatches: Vec<ObservedCliDispatch>,
    overflowed: bool,
}

#[derive(Debug, Default)]
struct DrainedCliDispatches {
    dispatches: Vec<ObservedCliDispatch>,
    overflowed: bool,
}

impl DrainedCliDispatches {
    fn is_empty(&self) -> bool {
        self.dispatches.is_empty() && !self.overflowed
    }
}

#[derive(Default)]
struct ChatWaitState {
    open_tools: usize,
    auth_wait_ids: std::collections::HashSet<u64>,
}

impl ChatWaitState {
    fn is_blocked(&self) -> bool {
        !self.auth_wait_ids.is_empty()
            && (self.open_tools == 0 || self.auth_wait_ids.len() >= self.open_tools)
    }
}

/// See [`Inner::held_ends`].
struct HeldEnd {
    since: chrono::DateTime<Utc>,
    completed_turn: Option<String>,
    outcome: Option<DoneStatus>,
}

/// The engine binary's stdio-to-HTTP MCP forwarder ([`zeron_mcp::proxy`]).
pub const MCP_PROXY_SUBCOMMAND: &str = "mcp-proxy";

/// How long a runtime parked between turns with nothing pending keeps its
/// agent process when its driver resumes sessions whole
/// ([`Harness::stops_when_idle`]). Then it is stopped, and the next message
/// resumes the session (`--resume`), paying a cold start once.
///
/// Measured (Claude CLI 2.1.322 against a local replay server, M5 Max): a
/// parked CLI holds ~130 MB phys_footprint (~200 MB with a real login and
/// plugins) and keeps waking at rest; a stopped one costs the next message
/// ~0.18 s more before its request leaves (0.22 s resumed vs 0.04 s warm,
/// medians of 5), with the whole context back. Two minutes covers reading
/// a reply and writing the next message in one sitting, so a conversation
/// in progress stays warm, while a chat left alone gives its memory back
/// soon.
///
/// Two guards don't trust the agent's own report of its work: the window
/// applies only to a CLI known to make that report (Claude's version gate,
/// in its driver), and before stopping one the engine looks at its
/// process's live children — anything but its configured MCP servers holds
/// it ([`zeron_harness::process::unexpected_descendants`]).
pub const AGENT_IDLE_STOP: std::time::Duration = std::time::Duration::from_secs(120);

/// The idle window of drivers not stopped after [`AGENT_IDLE_STOP`].
const SESSION_IDLE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// A live subagent silent this long is presumed lost (its terminal signal
/// went missing) and no longer holds its runtime.
const SUBAGENT_SILENCE: std::time::Duration = std::time::Duration::from_secs(4 * 60 * 60);

/// [`AGENT_IDLE_STOP`] for a chat open nowhere: nobody is reading the reply,
/// so a next message is unlikely soon. Counted from the later of the turn's
/// end and the moment its last viewer left. Measured (the ademark A5 shape:
/// five chats seeded, then at rest): its agents gone within 30 s, against
/// two minutes; the next message to such a chat costs the resume
/// (~0.2 s before its request leaves).
pub const UNWATCHED_IDLE_STOP: std::time::Duration = std::time::Duration::from_secs(30);

/// Who has a chat's transcript open: the app on this device or another
/// device ([`SessionsEngine::retain_viewer`]), and when the last one left.
#[derive(Default)]
struct Viewers {
    open: Mutex<HashMap<String, ViewState>>,
    /// Bumped on every change: parked runs re-check their idle window.
    changed: OnceLock<watch::Sender<u64>>,
}

#[derive(Default, Clone, Copy)]
struct ViewState {
    count: usize,
    /// When the count last fell to zero.
    left_at: Option<tokio::time::Instant>,
}

impl Viewers {
    fn sender(&self) -> &watch::Sender<u64> {
        self.changed.get_or_init(|| watch::channel(0).0)
    }

    fn bump(&self) {
        self.sender().send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// Whether the chat is open anywhere now, and when it was last left.
    fn state(&self, chat_id: &str) -> ViewState {
        lock(&self.open).get(chat_id).copied().unwrap_or_default()
    }
}

/// One open view of a chat's transcript ([`SessionsEngine::retain_viewer`]).
pub struct Viewer {
    viewers: Arc<Viewers>,
    chat_id: String,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        {
            let mut open = lock(&self.viewers.open);
            if let Some(state) = open.get_mut(&self.chat_id) {
                state.count = state.count.saturating_sub(1);
                if state.count == 0 {
                    state.left_at = Some(tokio::time::Instant::now());
                }
            }
        }
        self.viewers.bump();
    }
}

/// The idle window that applies to a chat now: the longer one while its
/// transcript is open anywhere.
fn window_now(
    inner: &Inner,
    chat_id: &str,
    watched_idle: std::time::Duration,
    unwatched_idle: std::time::Duration,
) -> std::time::Duration {
    if inner.view_state(chat_id).0 {
        watched_idle
    } else {
        unwatched_idle
    }
}

/// Turn-start hook: called with `(chat_id, cwd)`.
pub type TurnListener = Arc<dyn Fn(&str, &str) + Send + Sync>;

fn spawned_text(call: &ToolCall) -> Option<&str> {
    match call {
        ToolCall::Mcp { input, .. } | ToolCall::Unknown { input, .. }
            if call.is_create_thread() =>
        {
            input.as_ref()?.get("prompt")?.as_str().map(str::trim)
        }
        _ => None,
    }
}
#[path = "relays.rs"]
mod relays;
#[path = "warm_start.rs"]
mod warm_start;
pub use warm_start::WarmOutcome;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static IPC_EXPECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This process's engine serves an IPC port, once it's assembled
/// ([`SessionsEngine::set_ipc_port`]): runs started before then wait for it.
#[doc(hidden)]
pub fn expect_ipc_port(expected: bool) {
    IPC_EXPECTED.store(expected, std::sync::atomic::Ordering::Release);
}

#[derive(Clone)]
pub struct SessionsEngine {
    inner: Arc<Inner>,
}

impl Inner {
    fn scratch_root(&self) -> std::path::PathBuf {
        self.scratch_root
            .get()
            .cloned()
            .unwrap_or_else(|| crate::repos::home_dir().join(".zeron").join("scratch"))
    }

    fn tool_settings_for(&self, chat_id: Option<&str>) -> zeron_proto::tools::ToolSettingsState {
        let devices = lock(&self.device_hub)
            .as_ref()
            .is_some_and(|hub| hub.agent_access_enabled());
        let config = chat_id
            .and_then(|chat_id| self.workspace().and_then(|workspace| workspace.chat_config(chat_id)));
        self.registry.tool_settings_state(
            devices,
            config.as_ref().map_or(&[][..], |c| &c.disabled_tools),
        )
    }

    // The `zeron` CLI prints an image block as base64 text, so a run that can be handed a picture keeps MCP.
    fn pictures_over_mcp(&self, computer_control: bool) -> bool {
        let state = self.tool_settings_for(None);
        let disabled: std::collections::BTreeSet<&str> =
            state.disabled.iter().map(String::as_str).collect();
        computer_control
            || ["html_preview", "app_inspect"]
                .iter()
                .any(|tool| !disabled.contains(tool))
            || zeron_proto::tools::group_live(ToolGroup::Devices, &disabled)
    }

    fn run_guidance(
        &self,
        chat_id: &str,
        computer_control: bool,
        instructions: &str,
    ) -> Option<String> {
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        let state = self.tool_settings_for(Some(chat_id));
        let disabled = state.disabled.iter().map(String::as_str).collect();
        let live = |group| zeron_proto::tools::group_live(group, &disabled);
        #[cfg(target_os = "macos")]
        let computer_guidance =
            computer_control.then(|| crate::computer::js_tool::SESSION_GUIDANCE.to_owned());
        #[cfg(not(target_os = "macos"))]
        let computer_guidance =
            computer_control.then(crate::computer::tools::guidance::computer_tool_instructions);
        let delegation = self.delegation(chat_id);
        let delegation_guidance = Some(crate::routing::guidance::guidance(
            &self.registry.routing_settings(),
            crate::routing::guidance::own_model(config.as_ref()),
        ));
        let blocks: Vec<&str> = [
            Some(instructions).filter(|text| !text.is_empty()),
            computer_guidance
                .as_deref()
                .filter(|_| live(ToolGroup::Computer)),
            delegation_guidance
                .as_deref()
                .filter(|_| live(ToolGroup::Delegation)),
            delegation
                .instructions()
                .filter(|_| !disabled.contains("create_chat")),
            live(ToolGroup::Pages).then_some(zeron_proto::html_render::GUIDANCE),
            live(ToolGroup::Devices).then_some(crate::device_hub::DEVICE_TOOL_INSTRUCTIONS),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }

    fn agent_token_file(&self) -> Option<std::path::PathBuf> {
        lock(&self.ipc_token_file).clone().map(|path| {
            if self.registry.tool_settings().agents_use_full_token {
                path.with_file_name(zeron_rpc::ipc_auth::TOKEN_FILE_NAME)
            } else {
                path
            }
        })
    }

    fn hook_command(&self, chat_id: &str) -> Option<String> {
        let port = self.ipc_port.load(std::sync::atomic::Ordering::Relaxed);
        if port == 0 {
            return None;
        }
        let command = crate::managed::mcp_executable()?
            .to_string_lossy()
            .into_owned();
        let quote = |word: &str| format!("'{}'", word.replace('\'', "'\\''"));
        let port = port.to_string();
        Some(
            [command.as_str(), "hook", "--chat", chat_id, "--port", port.as_str()]
                .into_iter()
                .map(quote)
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// Only a delegated child gets a mid-run offer; top-level chats get the limit notice.
    fn limit_offer(&self, chat_id: &str, harness: HarnessId) -> Option<zeron_proto::LimitOffer> {
        let owner = self.doc_host()?.child_owner(chat_id)?;
        let offered: Vec<HarnessId> = self.registry.offered().iter().map(|d| d.id).collect();
        let now = now_ms();
        Some(crate::routing::quota::offer(
            &self.registry.routing_settings(),
            harness,
            owner.config.as_ref().map(crate::routing::target_of),
            &offered,
            &|id| self.quota.state(id, now),
            now,
        ))
    }

    // Delegated chats and chats another agent opened have no one typing.
    fn suggests_prompts(&self, chat_id: &str) -> bool {
        self.registry.prediction_settings().enabled
            && self
                .workspace()
                .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
                .is_some_and(|chat| chat.is_person_opened())
    }

    /// Claude Code under native policy Off loses its sub-agent tools while Delegation is live, so it still has a way to delegate; its tool server then says so (`ZERON_SIDE_CHATS_ONLY`).
    fn side_chats_only(&self, chat_id: &str, harness: HarnessId) -> bool {
        if !crate::routing::guidance::native_tools_off(&self.registry.routing_settings(), harness) {
            return false;
        }
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        let state = self.registry.tool_settings_state(
            false,
            config.as_ref().map_or(&[][..], |c| &c.disabled_tools),
        );
        let off = state.disabled.iter().map(String::as_str).collect();
        zeron_proto::tools::group_live(ToolGroup::Delegation, &off)
    }

    fn apply_native_policy(&self, chat_id: &str, harness: HarnessId, disabled: &mut Vec<String>) {
        if !self.side_chats_only(chat_id, harness) {
            return;
        }
        for tool in crate::routing::guidance::NATIVE_TOOLS {
            if !disabled.iter().any(|name| name == tool) {
                disabled.push(tool.to_string());
            }
        }
    }

    /// The host system prompt, then the chat's own instructions: what a run launches with.
    fn bot_identity(&self, chat_id: &str, instructions: &str) -> Option<String> {
        let workspace = self.workspace()?;
        let chat = workspace.chat(chat_id).ok()??;
        let bot = workspace
            .read_bots()
            .ok()?
            .into_iter()
            .find(|bot| bot.owns(&chat))?;
        let switch = |on: bool, tool: &str, what: &str| {
            if on {
                format!("{what} is on: use {tool}.")
            } else {
                format!("{what} is off for you.")
            }
        };
        let written = if instructions.trim().is_empty() {
            "They have written no instructions for you yet."
        } else {
            "Their instructions for you follow."
        };
        const BOT_RUNS: &str = "Unless their instructions say otherwise, a job runs by its shape. Before your first tool call on a job, write one line that names its shape from the list below and how you will run it; talk and a question you can answer need no such line. One connected job you do yourself, in this chat. The other shapes go to child chats with create_chat, and so does any job the person names a model for, however small, and any job they tell you to hand over; a job they tell you to do yourself, you do yourself.";
        const BOT_HANDS_OVER: &str = "Run a child on the harness and model the person names, else the one orchestrator_capabilities' notes fit to the job. The child knows nothing of this chat: write the whole task into its prompt, with whatever in your instructions and memory bears on it. When the person's message is itself the task, pass forward: true instead of rewriting it: the child gets their words and files as they sent them, and prompt carries only what you add. Tell the person in one line what you handed over and to which model, then end your turn. Its result wakes you. Check it yourself before you pass it on. After work you did or handed over, report in a short message of your own, not a child's text: what landed and where (the commit, file or link), which chat did it, what you checked yourself and what nobody has run or confirmed yet, and what you will do next or leave alone, and why. Report each time something lands or a decision is theirs, without waiting to be asked.";
        let off = |tool| self.tool_disabled(chat.config.as_ref(), tool);
        let hands_over = chat.delegated_by().is_none() && !off("create_chat");
        let plans = hands_over && !off("plan") && chat.mission().is_none();
        let work = [
            hands_over.then(|| BOT_RUNS.to_string()),
            hands_over.then(|| zeron_proto::delegation::JOB_SHAPES.to_string()),
            hands_over.then(|| BOT_HANDS_OVER.to_string()),
            plans.then(crate::rpc::bot_plan_brief),
        ]
        .into_iter()
        .flatten()
        .map(|part| format!("{part}\n\n"))
        .collect::<String>();
        Some(format!(
            "You are {name}, a Bot in Zeron: a saved agent the person set up, and this is one of your chats. Asked who you are, answer as {name}. {memory} {schedules}\n\n{work}{written}",
            name = bot.profile.name,
            memory = switch(bot.memory, "bot_memory", "Your memory between chats"),
            schedules = switch(bot.schedules, "bot_schedule", "Scheduling your own chats"),
        ))
    }

    fn instructions_for(&self, chat_id: &str) -> String {
        let chat = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id))
            .map(|config| config.instructions)
            .unwrap_or_default();
        [
            self.registry.system_prompt(),
            self.bot_identity(chat_id, &chat).unwrap_or_default(),
            chat,
        ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
    }

    fn computer(&self) -> Option<Arc<ComputerRuntime>> {
        lock(&self.computer).clone()
    }

    fn bind_delegates(&self, chat_id: &str, run_id: &str, parts: &mut [MessagePart]) {
        let Some(binds) = lock(&self.runs)
            .get(chat_id)
            .filter(|run| run.run_id == run_id)
            .map(|run| run.delegate_binds.clone())
        else {
            return;
        };
        lock(&binds).retain(|(task, child)| {
            let slot = parts.iter_mut().find_map(|part| match part {
                MessagePart::Tool {
                    call, subagent_ref, ..
                } if subagent_ref.is_none() && spawned_text(call) == Some(task.as_str()) => {
                    Some(subagent_ref)
                }
                _ => None,
            });
            match slot {
                Some(slot) => {
                    *slot = Some(child.clone());
                    false
                }
                None => true,
            }
        });
    }

    /// Also run before a segment reset, so a bind registered after the call's fold still lands.
    fn bind_tool_parts(&self, chat_id: &str, run_id: &str, parts: &mut [MessagePart]) {
        self.bind_delegates(chat_id, run_id, parts);
        self.bind_html_renders(chat_id, run_id, parts);
    }

    fn bind_html_renders(&self, chat_id: &str, run_id: &str, parts: &mut [MessagePart]) {
        let Some(binds) = lock(&self.runs)
            .get(chat_id)
            .filter(|run| run.run_id == run_id)
            .map(|run| run.html_binds.clone())
        else {
            return;
        };
        lock(&binds).retain(|(key, page)| {
            let slot = parts.iter_mut().find_map(|part| match part {
                MessagePart::Tool {
                    call,
                    html_render,
                    is_error,
                    ..
                } if html_render.is_none()
                    && !*is_error
                    && call
                        .html_render_html()
                        .filter(|html| !html.trim().is_empty())
                        .or_else(|| call.html_render_url())
                        .or_else(|| call.html_render_path())
                        .is_some_and(|html| crate::html_render::html_key(html) == *key) =>
                {
                    Some(html_render)
                }
                _ => None,
            });
            match slot {
                Some(slot) => {
                    *slot = Some(page.clone());
                    false
                }
                None => true,
            }
        });
    }

    fn computer_turn_ended(&self, chat_id: &str, turn_id: Option<String>) {
        if let (Some(computer), Some(turn_id)) = (self.computer(), turn_id) {
            computer.turn_ended(chat_id, &turn_id);
        }
    }
}

impl SessionsEngine {
    pub fn new(
        device_id: String,
        journal: Arc<RunJournal>,
        registry: Arc<HarnessRegistry>,
    ) -> Self {
        let (sessions_tx, _) = watch::channel(Vec::new());
        let agent_compacts = journal.agent_compacts();
        let mission_turns = journal.mission_turns();
        let goal_hosts = journal.goal_hosts();
        let chat_moves = journal.chat_moves();
        Self {
            inner: Arc::new(Inner {
                voice: crate::voice::VoiceManager::default(),
                device_id,
                runtime_tasks: Mutex::new(HashMap::new()),
                command_tasks: Mutex::new(HashMap::new()),
                shutting_down: std::sync::atomic::AtomicBool::new(false),
                revive_after_shutdown: std::sync::atomic::AtomicBool::new(true),
                revivals: Mutex::new(HashMap::new()),
                revivals_starting: Mutex::new(std::collections::HashSet::new()),
                cancelled_sends: Mutex::new(HashMap::new()),
                user_stops: Mutex::new(HashMap::new()),
                ipc_token_file: Mutex::new(None),
                viewers: Arc::default(),
                journal,
                registry: registry.clone(),
                ipc_port: std::sync::atomic::AtomicU16::new(0),
                ipc_expected: std::sync::atomic::AtomicBool::new(
                    IPC_EXPECTED.load(std::sync::atomic::Ordering::Acquire),
                ),
                ipc_ready: tokio::sync::Notify::new(),
                ipc_none: std::sync::atomic::AtomicBool::new(false),
                mcp_endpoint: Mutex::new(None),
                doc_host: Mutex::new(None),
                runs: Mutex::new(HashMap::new()),
                hubs: Mutex::new(HashMap::new()),
                token_rates: Mutex::new(HashMap::new()),
                statuses: Mutex::new(HashMap::new()),
                sessions_tx,
                activity_tx: OnceLock::new(),
                activity_task: Mutex::new(None),
                thread_activity: watch::channel(ThreadActivities::new()).0,
                last_requests: Mutex::new(HashMap::new()),
                harness_sessions: Mutex::new(HashMap::new()),
                pending_branches: Mutex::new(HashMap::new()),
                memory_folders: Mutex::new(HashMap::new()),
                goal_caps_unheld: Mutex::new(HashSet::new()),
                relays: Mutex::new(relays::Relays::default()),
                goal_hosts: Mutex::new(goal_hosts),
                forked_at: Mutex::new(HashMap::new()),
                sidechat_contexts: Mutex::new(HashMap::new()),
                compacting: Mutex::new(std::collections::HashSet::new()),
                compaction_timed_out: Mutex::new(std::collections::HashSet::new()),
                agent_compacts: Mutex::new(agent_compacts),
                chat_moves: Mutex::new(chat_moves),
                chat_moves_resumed: std::sync::atomic::AtomicBool::new(false),
                mission_turns: Mutex::new(mission_turns),
                agent_compacted: Mutex::new(std::collections::HashSet::new()),
                compact_owed: Mutex::new(HashMap::new()),
                compacted_owed: Mutex::new(HashMap::new()),
                work_tree_owed: Mutex::new(HashMap::new()),
                restart_owed: Mutex::new(HashMap::new()),
                ask_stops: Mutex::new(()),
                reviving: Mutex::new(std::collections::HashSet::new()),
                rejected_resumes: Mutex::new(HashMap::new()),
                fresh_start_notices: Mutex::new(std::collections::HashSet::new()),
                titles: OnceLock::new(),
                predictions: Arc::default(),
                generated_images: OnceLock::new(),
                provider_instances: OnceLock::new(),
                scratch_root: OnceLock::new(),
                turn_listener: OnceLock::new(),
                work_trees: OnceLock::new(),
                computer: Mutex::new(None),
                device_hub: Mutex::new(None),
                resume_schedule: OnceLock::new(),
                quota: crate::routing::quota::QuotaBook::new(),
                plugins: OnceLock::new(),
                mcp_servers: OnceLock::new(),
                warm: Mutex::new(HashMap::new()),
                warm_leases: Mutex::new(None),
                delegations: OnceLock::new(),
                async_delegation: OnceLock::new(),
                held_ends: Mutex::new(HashMap::new()),
                resuming: Mutex::default(),
                runtime_waits: Mutex::new(HashMap::new()),
                cli_shim_ready: std::sync::atomic::AtomicBool::new(
                    zeron_harness::zeron_cli_bin_dir().is_some(),
                ),
                wait_state: Mutex::new(HashMap::new()),
                auth_dispatches: Mutex::new(HashMap::new()),
                dispatch_wakes: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Record the loopback IPC port this engine serves. Runs started after
    /// this carry Zeron's tools; until then, or with 0, agents get none.
    pub fn set_ipc_port(&self, port: u16) {
        self.inner
            .ipc_port
            .store(port, std::sync::atomic::Ordering::Release);
        self.inner.ipc_ready.notify_waiters();
    }

    /// Record that this engine serves no IPC port: a run revived on boot
    /// goes on at once rather than waiting for a port never coming.
    pub fn set_no_ipc_port(&self) {
        self.inner
            .ipc_none
            .store(true, std::sync::atomic::Ordering::Release);
        self.inner.ipc_ready.notify_waiters();
    }

    #[cfg(test)]
    async fn ipc_port_ready(&self, limit: std::time::Duration) {
        self.inner.ipc_port_ready(limit).await;
    }

    /// Record whether `managed::ensure_cli_shim` succeeded for this engine.
    pub fn set_cli_shim_ready(&self, ready: bool) {
        self.inner
            .cli_shim_ready
            .store(ready, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn set_delegations(&self, delegations: crate::delegation::Delegations) {
        let _ = self.inner.delegations.set(delegations);
    }

    pub fn delegations(&self) -> crate::delegation::Delegations {
        self.inner
            .delegations
            .get()
            .expect("delegations are set as the engine is assembled")
            .clone()
    }

    pub(crate) fn set_async_delegation(&self, setting: Arc<crate::orchestration::AsyncDelegation>) {
        let _ = self.inner.async_delegation.set(setting);
    }

    pub fn async_delegation(&self) -> Arc<crate::orchestration::AsyncDelegation> {
        self.inner
            .async_delegation
            .get()
            .expect("the setting is set as the engine is assembled")
            .clone()
    }

    /// Which chat a request of the Zeron call its agent makes became
    /// ([`AgentEvent::Handed`]), for the call's row to open. False with no
    /// turn to show it in.
    pub(crate) fn note_handed(&self, chat_id: &str, handed: AgentEvent) -> bool {
        self.turn_in_flight(chat_id) && self.inject_event(chat_id, handed)
    }

    /// What `chat_id` delegated changed: its row shows what it waits on, and
    /// an end held back is marked once nothing is.
    pub(crate) fn refresh_delegated(&self, chat_id: &str) {
        self.inner.refresh_delegated(chat_id);
    }

    /// The person's Stop: nothing `chat_id` delegated wakes it again, and an
    /// end held back for it is dropped. The children that still ran, for the
    /// caller to stop.
    pub(crate) fn stop_delegated(&self, chat_id: &str) -> Vec<String> {
        let Some(delegations) = self.inner.delegations.get() else {
            return Vec::new();
        };
        let turn = self
            .turn_in_flight(chat_id)
            .then(|| self.inner.doc_host())
            .flatten()
            .map(|host| crate::delegation::current_turn(&host, chat_id));
        let held = delegations.waiting_on(chat_id).is_some();
        let stopped = delegations.stop_parent(chat_id, turn.as_deref());
        if held {
            lock(&self.inner.held_ends).remove(chat_id);
            if turn.is_none() && !self.turn_in_flight(chat_id) {
                // Stopped, not finished.
                self.inner.set_status_with_completion(
                    chat_id,
                    SessionStatus::Idle,
                    false,
                    None,
                    false,
                    Some(DoneStatus::Interrupted),
                );
            }
        }
        stopped.into_iter().map(|task| task.child_chat_id).collect()
    }

    pub(crate) fn voice_manager(&self) -> crate::voice::VoiceManager {
        self.inner.voice.clone()
    }

    /// Record where the agent-scoped bearer lives (`{data_dir}/ipc-token-agent`).
    /// The injected MCP server gets `ZERON_IPC_TOKEN_FILE` and reads the file
    /// at dial time, so it follows token rotation across engine restarts.
    pub fn set_ipc_token_file(&self, path: std::path::PathBuf) {
        *lock(&self.inner.ipc_token_file) = Some(path);
    }

    /// Serve Zeron's MCP tools to this engine's agents from the engine itself
    /// ([`zeron_mcp::http`]), over `service` (the engine's RPC, reached as
    /// each run's agent: [`zeron_rpc::agent_service`]). Runs started after
    /// this get a token for it rather than a `zeron mcp` process.
    /// `service` holds this engine, and the endpoint lives here: retirement
    /// severs that ([`Self::clear_doc_host`]).
    pub async fn serve_mcp_endpoint(
        &self,
        service: Arc<dyn zeron_rpc::RpcService>,
    ) -> std::io::Result<()> {
        let external = self
            .inner
            .mcp_servers
            .get()
            .map(crate::mcp_servers::McpServers::gateway);
        let pool = self
            .inner
            .mcp_servers
            .get()
            .map(crate::mcp_servers::McpServers::external_pool);
        self.serve_mcp_endpoint_with_backends(service, external, pool)
            .await
    }

    /// Like [`Self::serve_mcp_endpoint`], with an explicit external MCP proxy
    /// override.
    pub async fn serve_mcp_endpoint_with_external(
        &self,
        service: Arc<dyn zeron_rpc::RpcService>,
        external: Option<Arc<dyn zeron_mcp::http::ExternalMcpProxy>>,
    ) -> std::io::Result<()> {
        let pool = self
            .inner
            .mcp_servers
            .get()
            .map(crate::mcp_servers::McpServers::external_pool);
        self.serve_mcp_endpoint_with_backends(service, external, pool)
            .await
    }

    /// Like [`Self::serve_mcp_endpoint`], with explicit gateway proxy and
    /// pooled external MCP backend overrides.
    pub async fn serve_mcp_endpoint_with_backends(
        &self,
        service: Arc<dyn zeron_rpc::RpcService>,
        external: Option<Arc<dyn zeron_mcp::http::ExternalMcpProxy>>,
        pool: Option<Arc<dyn zeron_mcp::ExternalMcpPool>>,
    ) -> std::io::Result<()> {
        let tools_pool = pool.clone();
        let inner_weak = Arc::downgrade(&self.inner);
        let wait_observer: zeron_mcp::BlockingWaitObserver =
            Arc::new(move |chat_id: &str, wait_id: u64, active: bool| {
                if let Some(inner) = inner_weak.upgrade() {
                    inner.note_auth_blocking_wait(chat_id, wait_id, active);
                }
            });
        let inner_weak_dispatch = Arc::downgrade(&self.inner);
        let dispatch_observer: zeron_mcp::ToolDispatchObserver =
            Arc::new(move |chat_id: &str, dispatch: zeron_mcp::AuthenticatedToolDispatch| {
                if let Some(inner) = inner_weak_dispatch.upgrade() {
                    inner.note_auth_tool_dispatch(chat_id, dispatch);
                }
            });
        let inner_weak_tools = Arc::downgrade(&self.inner);
        let factory: zeron_mcp::http::ToolsFactory = Arc::new(move |origin: &zeron_mcp::Origin| {
            let chat = origin.chat_id.clone().unwrap_or_default();
            let agent = || zeron_rpc::memory_client(zeron_rpc::agent_service(service.clone(), chat.clone()));
            let tools = zeron_mcp::Tools::with_pool(
                Arc::new(zeron_mcp::Zeron::with_client(agent(), origin.clone())),
                tools_pool.clone(),
            )
            .with_wait_observer(wait_observer.clone())
            .with_dispatch_observer(dispatch_observer.clone());
            if origin.chat_id.is_none() {
                return Arc::new(tools);
            }
            let secret_of = inner_weak_tools.clone();
            let secret_chat = chat.clone();
            let full_token = inner_weak_tools
                .upgrade()
                .is_some_and(|inner| inner.registry.tool_settings().agents_use_full_token);
            let client = if full_token {
                zeron_rpc::memory_client(service.clone())
            } else {
                agent()
            };
            let mut thread = zeron_mcp::ThreadTools::new(client, chat.clone())
                .with_delegation(origin.delegation)
                .with_waits_on_background(origin.waits_on_background)
                .with_run_secret_source(Arc::new(move || {
                    let inner = secret_of.upgrade()?;
                    lock(&inner.runs)
                        .get(&secret_chat)
                        .map(|run| run.computer.secret.clone())
                }));
            let port = inner_weak_tools
                .upgrade()
                .map_or(0, |inner| inner.ipc_port.load(std::sync::atomic::Ordering::Relaxed));
            if port != 0 {
                thread = thread.with_ipc_port(port);
            }
            Arc::new(tools.with_thread_tools(Arc::new(thread)))
        });
        let endpoint =
            zeron_mcp::http::McpHttpServer::bind_with_backends(factory, external, pool).await?;
        #[cfg(unix)]
        endpoint.set_peer_authorizer(Arc::new(|peer_pid: u32, origin: &zeron_mcp::Origin| {
            let Some(chat_id) = origin.chat_id.as_deref().filter(|s| !s.is_empty()) else {
                return false;
            };
            zeron_harness::process::registry::authorize_peer_pid_for_chat(peer_pid, chat_id)
        }));
        *lock(&self.inner.mcp_endpoint) = Some(Arc::new(endpoint));
        Ok(())
    }

    /// Override the MCP endpoint's kernel peer-PID authorizer (for in-process
    /// integration test fixtures that do not spawn a real child process).
    pub fn set_mcp_peer_authorizer(&self, auth: zeron_mcp::http::PeerAuthorizer) {
        if let Some(ep) = lock(&self.inner.mcp_endpoint).as_ref() {
            ep.set_peer_authorizer(auth);
        }
    }

    /// `chat_id`'s transcript is open (in this device's app or another
    /// device's) until the guard drops: its parked agent gets the longer
    /// idle window ([`AGENT_IDLE_STOP`], not [`UNWATCHED_IDLE_STOP`]).
    pub fn retain_viewer(&self, chat_id: &str) -> Viewer {
        lock(&self.inner.viewers.open)
            .entry(chat_id.to_owned())
            .or_default()
            .count += 1;
        self.inner.viewers.bump();
        Viewer {
            viewers: self.inner.viewers.clone(),
            chat_id: chat_id.to_owned(),
        }
    }

    /// Wire the plugins service: local runs get its native MCP servers.
    pub fn set_plugins(&self, plugins: crate::plugins::Plugins) {
        let _ = self.inner.plugins.set(plugins);
    }

    /// Wire the managed external MCP servers service: runs get enabled remote
    /// (gateway) and stdio servers stamped into `extra_mcp`.
    pub fn set_mcp_servers(&self, mcp_servers: Arc<crate::mcp_servers::McpServers>) {
        let _ = self.inner.mcp_servers.set(mcp_servers);
    }

    /// Wire the doc host (called once at engine assembly; the two services are mutually
    /// referential by design — sessions stream into docs, docs execute commands here).
    pub fn set_doc_host(&self, host: DocHost) {
        // First set wins (the OnceLock contract this slot replaced).
        let mut slot = lock(&self.inner.doc_host);
        if slot.is_none() {
            *slot = Some(host);
        }
    }

    /// Sever the doc-host back-edge (runtime retirement; the doc host's
    /// `shutdown_workers` clears its own sessions edge). Every access site
    /// already treats a missing doc host as "not wired".
    pub fn clear_doc_host(&self) {
        lock(&self.inner.doc_host).take();
        lock(&self.inner.computer).take();
        lock(&self.inner.mcp_endpoint).take();
    }

    pub fn set_computer(&self, computer: Arc<ComputerRuntime>) {
        let mut slot = lock(&self.inner.computer);
        if slot.is_none() {
            *slot = Some(computer);
        }
    }

    pub fn computer(&self) -> Option<Arc<ComputerRuntime>> {
        self.inner.computer()
    }

    pub fn set_device_hub(&self, hub: Arc<crate::device_hub::DeviceHub>) {
        *lock(&self.inner.device_hub) = Some(hub);
    }

    pub(crate) fn workspace(&self) -> Option<crate::workspace_host::WorkspaceHost> {
        self.inner.workspace()
    }

    #[cfg(test)]
    pub(crate) fn instructions_for(&self, chat_id: &str) -> String {
        self.inner.instructions_for(chat_id)
    }

    pub(crate) fn auto_compacts(&self, chat_id: &str) -> bool {
        self.inner.auto_compacts(chat_id)
    }

    /// Bind generated-image intake to the same profile store used by attachment RPCs.
    /// Where projectless chats' scratch folders resolve (set once at boot).
    pub(crate) fn set_scratch_root(&self, root: std::path::PathBuf) {
        let _ = self.inner.scratch_root.set(root);
    }

    pub fn set_provider_instances(&self, store: crate::provider_instances::ProviderInstancesStore) {
        let _ = self.inner.provider_instances.set(store);
    }

    pub(crate) fn harness_for_chat(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
    ) -> Result<Arc<dyn Harness>, EngineError> {
        Ok(self.inner.resolve_for_chat(chat_id, harness_id)?.0)
    }

    pub fn set_generated_images(
        &self,
        uploads: crate::uploads::Uploads,
        allowed_root: std::path::PathBuf,
    ) {
        let _ = self.inner.generated_images.set((uploads, allowed_root));
    }

    /// Wire the chat auto-titler (called once at engine assembly). After each
    /// completed exchange the run task fires it for still-untitled chats.
    pub fn set_titles(&self, titles: crate::titles::TitleGenerator) {
        let _ = self.inner.titles.set(titles);
    }

    /// End the live run of every chat whose row leaves the workspace (called
    /// once at engine assembly). Nobody can message a deleted chat, so a run
    /// parked after its last turn only held its agent process tree — and that
    /// tree's MCP servers — until the idle reaper, or longer while background
    /// work held the reaper off. One follower covers every way a row goes:
    /// Delete on this device or another, a Cloud parent's children, a deleted
    /// project's chats, the orphan sweep in `spaces`, voice's empty segments.
    /// It ends the run with [`Self::terminate`], the Stop's teardown, so held
    /// questions and subagent bookkeeping settle as they do there.
    ///
    /// Only a row seen and then gone counts: a run may start before its row
    /// syncs in, and that is not a deletion. Archiving keeps the row, so an
    /// archived chat's run goes on (a send revives an archived chat).
    pub fn follow_chat_deletions(&self, mut chats: watch::Receiver<Vec<zeron_proto::Chat>>) {
        let weak = Arc::downgrade(&self.inner);
        let mut known: std::collections::HashSet<String> =
            chats.borrow_and_update().iter().map(|c| c.id.clone()).collect();
        tokio::spawn(async move {
            while chats.changed().await.is_ok() {
                let now: std::collections::HashSet<String> =
                    chats.borrow_and_update().iter().map(|c| c.id.clone()).collect();
                let Some(inner) = weak.upgrade() else { return };
                let sessions = SessionsEngine { inner };
                for gone in known.difference(&now) {
                    if !sessions.has_run(gone) {
                        continue;
                    }
                    tracing::info!(chat = %gone, "chat deleted; ending its run");
                    let sessions = sessions.clone();
                    let chat_id = gone.clone();
                    tokio::spawn(async move {
                        if let Err(err) = sessions.terminate(&chat_id).await {
                            tracing::warn!(chat = %chat_id, error = %err, "ending a deleted chat's run failed");
                        }
                    });
                }
                known = now;
            }
        });
    }

    pub fn follow_chat_agents(&self, mut chats: watch::Receiver<Vec<zeron_proto::Chat>>) {
        let weak = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let held: Vec<String> = lock(&inner.statuses)
                    .iter()
                    .filter(|(_, row)| row.goal.is_some())
                    .map(|(chat_id, _)| chat_id.clone())
                    .collect();
                let sessions = SessionsEngine { inner };
                let left: Vec<String> = {
                    let chats = chats.borrow_and_update();
                    held.into_iter()
                        .filter(|chat_id| {
                            chats.iter().any(|chat| {
                                &chat.id == chat_id
                                    && chat
                                        .config
                                        .as_ref()
                                        .is_some_and(|config| config.harness != HarnessId::ClaudeCode)
                            }) && sessions.live_harness(chat_id) != Some(HarnessId::ClaudeCode)
                        })
                        .collect()
                };
                for chat_id in left {
                    sessions.drop_goal(&chat_id);
                }
                drop(sessions);
                if chats.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    /// Wire the turn-start listener (called once at engine assembly).
    pub fn defer_start(&self, chat_id: &str, at: i64) -> bool {
        self.inner
            .resume_schedule
            .get()
            .map(|schedule| schedule.defer_start(chat_id, at))
            .is_some()
    }

    pub fn limit_holds(&self, chat_id: &str) -> bool {
        self.inner
            .resume_schedule
            .get()
            .is_some_and(|schedule| schedule.holds(chat_id, now_ms()))
    }

    pub fn resolve_limit_offer(
        &self,
        chat_id: &str,
        choice: crate::resume_schedule::OfferResolution,
    ) -> Option<zeron_proto::LimitOffer> {
        self.inner
            .resume_schedule
            .get()
            .and_then(|schedule| schedule.resolve_offer(chat_id, choice))
    }

    pub fn deferred_until(&self, chat_id: &str) -> Option<i64> {
        self.inner
            .resume_schedule
            .get()
            .and_then(|schedule| schedule.deferred_until(chat_id))
    }

    pub fn quota(&self) -> &Arc<crate::routing::quota::QuotaBook> {
        &self.inner.quota
    }

    pub fn set_resume_schedule(&self, schedule: crate::resume_schedule::ResumeSchedule) {
        let _ = self.inner.resume_schedule.set(schedule);
    }

    pub(crate) fn resume_schedule(&self) -> Option<&crate::resume_schedule::ResumeSchedule> {
        self.inner.resume_schedule.get()
    }

    pub fn set_turn_listener(&self, listener: TurnListener) {
        let _ = self.inner.turn_listener.set(listener);
    }

    pub fn set_work_trees(&self, work_trees: crate::work_trees::WorkTrees) {
        let _ = self.inner.work_trees.set(work_trees);
    }

    pub fn work_trees(&self) -> Option<&crate::work_trees::WorkTrees> {
        self.inner.work_trees.get()
    }

    pub fn owe_work_tree_note(&self, chat_id: &str, note: String) {
        lock(&self.inner.work_tree_owed).insert(chat_id.to_string(), note);
    }

    fn note_turn_start(&self, chat_id: &str, cwd: &str) {
        self.inner.predictions.clear(chat_id);
        let suggests = self.inner.suggests_prompts(chat_id);
        if let Some(run) = lock(&self.inner.runs).get(chat_id) {
            run.turn.set_prompt_suggestions(suggests);
        }
        if let Some(listener) = self.inner.turn_listener.get() {
            listener(chat_id, cwd);
        }
    }

    fn doc_handle(&self, chat_id: &str) -> Result<Arc<ChatDocHandle>, EngineError> {
        let host = self
            .inner
            .doc_host()
            .ok_or_else(|| EngineError::Other("doc host not wired into sessions engine".into()))?;
        host.open(chat_id)
    }

    /// Status watch: the full session list, re-sent on every transition.
    pub fn watch_sessions(&self) -> watch::Receiver<Vec<Session>> {
        self.inner
            .activity_tx
            .get()
            .unwrap_or(&self.inner.sessions_tx)
            .subscribe()
    }

    pub fn agent_id(&self, chat_id: &str, spawn: &str) -> Option<String> {
        lock(&self.inner.runs)
            .get(chat_id)
            .and_then(|h| h.turn.agent_id(spawn))
    }

    pub fn expect_relay(&self, chat_id: &str, row: &str, spawn: &str, text: &str) {
        lock(&self.inner.relays).expect(chat_id, row, spawn, text);
    }

    pub fn relay_taken(&self, chat_id: &str, row: &str) {
        lock(&self.inner.relays).taken(chat_id, row);
    }

    pub fn relay_untaken(&self, chat_id: &str, row: &str) {
        lock(&self.inner.relays).untaken(chat_id, row);
    }

    pub fn relay_expected(&self, chat_id: &str, row: &str) -> bool {
        lock(&self.inner.relays).expects(chat_id, row)
    }

    pub fn relay_dropped(&self, chat_id: &str, row: &str) -> Option<(String, String)> {
        lock(&self.inner.relays)
            .dropped(chat_id, row)
            .map(|r| (r.spawn, r.text))
    }

    /// Ask the chat's live run to stop one background task: a process the
    /// runtime lists, else a subagent by its spawn tool id (harnesses without
    /// a stop ignore it). False when no live run takes it.
    pub fn stop_background_task(&self, chat_id: &str, task_id: &str) -> bool {
        lock(&self.inner.runs).get(chat_id).is_some_and(|h| {
            h.turn.stop_background_process(task_id) || h.stop_tx.send(task_id.to_owned()).is_ok()
        })
    }

    pub fn bind_html_render(
        &self,
        chat_id: &str,
        html: &str,
        page: zeron_proto::html_render::HtmlRenderRef,
    ) {
        if let Some(run) = lock(&self.inner.runs).get(chat_id) {
            lock(&run.html_binds).push((crate::html_render::html_key(html), page));
        }
    }

    pub fn bind_delegate(&self, chat_id: &str, task: &str, child_chat_id: &str) {
        if let Some(run) = lock(&self.inner.runs).get(chat_id) {
            lock(&run.delegate_binds).push((task.trim().to_string(), child_chat_id.to_string()));
        }
    }

    /// A status row for `chat_id`, as a run would leave (tests).
    #[cfg(test)]
    pub(crate) fn seed_status(&self, chat_id: &str, status: SessionStatus) {
        self.inner.set_status(chat_id, status, true);
    }

    pub fn session_status(&self, chat_id: &str) -> Option<Session> {
        lock(&self.inner.statuses).get(chat_id).cloned()
    }

    /// Whether this harness takes a prompt *during* a turn, rather than only at
    /// the boundary between turns. The queue drain's central question: a
    /// mid-turn agent gets the message now, everything else holds it until the
    /// turn ends. Catalog lookup only — never spawns.
    pub fn steers_mid_turn(&self, harness: HarnessId) -> bool {
        self.inner
            .registry
            .descriptors()
            .iter()
            .find(|d| d.id == harness)
            .is_some_and(HarnessDescriptor::steers_mid_turn)
    }

    /// Whether this chat has a turn in flight — streaming, or parked on a
    /// question it is still owed an answer to (see [`is_active`]). A persistent
    /// session parked BETWEEN turns is not: it holds a warm child with nothing
    /// outstanding, and takes the next prompt straight through its mailbox.
    /// When the turn now running started (epoch millis), while one is.
    pub fn turn_started_ms(&self, chat_id: &str) -> Option<i64> {
        lock(&self.inner.statuses)
            .get(chat_id)
            .filter(|session| is_active(session))
            .and_then(|session| session.started_at)
            .map(|started| started.timestamp_millis())
    }

    pub fn turn_in_flight(&self, chat_id: &str) -> bool {
        lock(&self.inner.statuses)
            .get(chat_id)
            .is_some_and(is_active)
    }

    pub(crate) fn mission(&self, chat_id: &str) -> Option<zeron_proto::ChatMission> {
        self.inner.mission(chat_id)
    }

    pub(crate) fn set_mission_turn(&self, chat_id: &str, message_id: Option<&str>) {
        let mut turns = lock(&self.inner.mission_turns);
        let changed = match message_id {
            Some(id) => turns.insert(chat_id.to_string(), id.to_string()).as_deref() != Some(id),
            None => turns.remove(chat_id).is_some(),
        };
        if changed {
            self.inner.journal.save_mission_turns(&turns);
        }
    }

    pub(crate) fn mission_turn(&self, chat_id: &str) -> Option<String> {
        lock(&self.inner.mission_turns).get(chat_id).cloned()
    }

    /// Whether the chat's live runtime still runs background work (subagents,
    /// background shells) — parked or not: what its driver reports, or the
    /// subagents its session is parked on.
    pub fn holds_background_work(&self, chat_id: &str) -> bool {
        self.inner.driver_reports_background(chat_id)
            || self
                .session_status(chat_id)
                .is_some_and(|s| s.held_by_subagents)
    }

    /// The run's exit only stamps this work stopped: nothing else tells the chat or the agent.
    fn note_restart_ends_work(&self, chat_id: &str) {
        let (tasks, subagents) = self.inner.background_work(chat_id);
        if tasks + subagents as usize == 0 {
            return;
        }
        let rows = self
            .session_status(chat_id)
            .map(|s| s.background_tasks)
            .unwrap_or_default();
        let agents = rows
            .iter()
            .filter(|t| t.kind == zeron_proto::BackgroundTaskKind::Agent)
            .count();
        let subagents = (subagents as usize).max(agents);
        let processes = tasks.saturating_sub(agents);
        let count =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut ended = Vec::new();
        if subagents > 0 {
            ended.push(count(subagents, "sub-agent", "sub-agents"));
        }
        if processes > 0 {
            ended.push(count(
                processes,
                "background process",
                "background processes",
            ));
        }
        let mut ended = ended.join(" and ");
        let commands: Vec<String> = rows
            .iter()
            .filter(|t| t.kind != zeron_proto::BackgroundTaskKind::Agent)
            .map(|t| t.command.chars().take(80).collect::<String>())
            .filter(|command| !command.trim().is_empty())
            .take(3)
            .collect();
        if !commands.is_empty() {
            ended.push_str(&format!(" ({})", commands.join("; ")));
        }
        self.write_system_note(
            chat_id,
            "Restarting the agent ended its background work",
            Some(&format!(
                "A changed setting needed a new agent process. That ended {ended} before they finished."
            )),
        );
        lock(&self.inner.restart_owed).insert(
            chat_id.to_string(),
            format!(
                "Zeron restarted your process to apply a changed run setting. That ended {ended} before they finished: their work is not done and no result is coming. Start them again if it is still needed."
            ),
        );
    }

    fn restart_ends_work(&self, chat_id: &str, in_place: bool) -> bool {
        let (tasks, subagents) = self.inner.background_work(chat_id);
        !in_place && tasks + subagents as usize > 0
    }

    /// The chat's agent says it waits on these background processes (or,
    /// `waiting` false, no longer): its turn's end reads as a wait on them
    /// (see [`ParkedWait`]).
    pub fn await_background(
        &self,
        chat_id: &str,
        task_ids: &[String],
        waiting: bool,
    ) -> Result<zeron_harness::MarkOutcome, AwaitRefused> {
        let turn = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.turn.clone())
            .ok_or(AwaitRefused::NoRun)?;
        turn.mark_awaited(task_ids, waiting).map_err(|refused| match refused {
            zeron_harness::MarkRefused::NoWake => AwaitRefused::NoWake,
        })
    }

    /// The person's Stop waiting: what the agent said it waits on no longer
    /// holds the chat. False when no live runtime runs it.
    pub fn stop_waiting(&self, chat_id: &str) -> bool {
        let Some(turn) = lock(&self.inner.runs).get(chat_id).map(|h| h.turn.clone()) else {
            return false;
        };
        turn.clear_awaited();
        true
    }

    /// Show a background command `chat_id`'s agent started with
    /// `run_command` (here or on another device) on its session row, with
    /// its runtime's own background processes ([`crate::commands::Commands::show`]).
    pub fn show_command(&self, chat_id: &str, command: crate::commands::CommandTask) {
        lock(&self.inner.command_tasks)
            .entry(chat_id.to_owned())
            .or_default()
            .push(command);
        self.inner.publish_background_tasks(chat_id);
    }

    /// Keep showing those of `chat_id`'s commands on `device` that `keep`
    /// says still run (and every command elsewhere).
    pub fn retain_commands(
        &self,
        chat_id: &str,
        device: &Option<String>,
        keep: impl Fn(&str) -> bool,
    ) {
        let changed = {
            let mut shown = lock(&self.inner.command_tasks);
            let Some(commands) = shown.get_mut(chat_id) else {
                return;
            };
            let before = commands.len();
            commands.retain(|c| &c.device != device || keep(&c.id));
            let changed = commands.len() != before;
            if commands.is_empty() {
                shown.remove(chat_id);
            }
            changed
        };
        if changed {
            self.inner.publish_background_tasks(chat_id);
        }
    }

    /// No longer show one of `chat_id`'s commands (the person stopped it).
    pub fn hide_command(&self, chat_id: &str, task_id: &str) {
        let device = lock(&self.inner.command_tasks)
            .get(chat_id)
            .and_then(|commands| commands.iter().find(|c| c.task.id == task_id))
            .map(|c| (c.device.clone(), c.id.clone()));
        if let Some((device, id)) = device {
            self.retain_commands(chat_id, &device, |shown| shown != id);
        }
    }

    /// How many of `chat_id`'s commands on `device` are shown.
    pub fn shown_commands_on(&self, chat_id: &str, device: &Option<String>) -> usize {
        lock(&self.inner.command_tasks)
            .get(chat_id)
            .map_or(0, |commands| {
                commands.iter().filter(|c| &c.device == device).count()
            })
    }

    /// Keep `chat_id`'s row fresh while it shows running commands, as a live
    /// run's heartbeat does.
    pub fn heartbeat(&self, chat_id: &str) {
        self.inner.touch_session(chat_id);
    }

    /// The tail of one background process's output; `None` when no live
    /// runtime lists it.
    pub async fn background_task_output(
        &self,
        chat_id: &str,
        task_id: &str,
    ) -> Option<zeron_proto::BackgroundTaskOutput> {
        let turn = lock(&self.inner.runs).get(chat_id)?.turn.clone();
        let task_id = task_id.to_owned();
        tokio::task::spawn_blocking(move || turn.background_output(&task_id))
            .await
            .ok()
            .flatten()
    }

    /// One chunk of a command's whole output, read from this host's run
    /// journal and redacted (`ReadToolOutput`, [`crate::tool_output`]).
    pub async fn read_tool_output(
        &self,
        doc_id: &str,
        tool_id: &str,
        requested_execution_key: Option<&str>,
        offset: u64,
    ) -> Result<zeron_proto::ToolOutputChunk, crate::tool_output::ToolOutputError> {
        // Fail closed: require both a readable transcript doc containing the
        // finalized, non-suppressed `ToolCall::Exec` part AND an affirmative
        // `ToolOutputDecision::Allowed` persisted alongside the journal result.
        // A doc lookup error, entry-read error, absent part, unresolved part,
        // mismatched execution key, or legacy request against an ambiguous
        // reused `tool_id` MUST NEVER fall through to raw journal output.
        if let Some(req) = requested_execution_key
            && req.is_empty()
        {
            return Err(crate::tool_output::ToolOutputError::NotAvailable);
        }
        let handle = self
            .doc_handle(doc_id)
            .map_err(|_| crate::tool_output::ToolOutputError::NotAvailable)?;
        let entries = handle
            .doc()
            .read_entries()
            .map_err(|_| crate::tool_output::ToolOutputError::NotAvailable)?;
        let matching_parts: Vec<(&zeron_proto::ToolCall, bool, bool, Option<String>)> = entries
            .iter()
            .flat_map(|entry| entry.parts.iter())
            .filter_map(|part| match part {
                MessagePart::Tool {
                    id,
                    call,
                    resolved,
                    privacy_suppressed,
                    execution_key,
                    ..
                } if id == tool_id => {
                    Some((call, *resolved, *privacy_suppressed, execution_key.clone()))
                }
                _ => None,
            })
            .collect();
        let selected = match requested_execution_key {
            Some(req_key) => matching_parts
                .into_iter()
                .rev()
                .find(|(_, _, _, key)| key.as_deref() == Some(req_key)),
            None => {
                // Legacy client without `executionKey`: fail closed whenever
                // `tool_id` is absent OR ambiguous (reused across runs/parts).
                if matching_parts.len() != 1 {
                    return Err(crate::tool_output::ToolOutputError::NotAvailable);
                }
                matching_parts.into_iter().next()
            }
        };
        let execution_key = match selected {
            None => return Err(crate::tool_output::ToolOutputError::NotAvailable),
            Some((_, _, true, _)) => return Err(crate::tool_output::ToolOutputError::NotACommand),
            Some((call, _, false, _)) if !matches!(call, zeron_proto::ToolCall::Exec { .. }) => {
                return Err(crate::tool_output::ToolOutputError::NotACommand);
            }
            Some((_, false, false, _)) => {
                return Err(crate::tool_output::ToolOutputError::NotFinished);
            }
            Some((_, true, false, None)) => {
                // Fail closed: require a host-minted execution key binding the
                // document part, journal exchange, and release decision.
                return Err(crate::tool_output::ToolOutputError::NotAvailable);
            }
            Some((_, true, false, Some(key))) => key,
        };
        let journal = self.inner.journal.clone();
        let (doc_id, tool_id) = (doc_id.to_owned(), tool_id.to_owned());
        tokio::task::spawn_blocking(move || {
            crate::tool_output::read(&journal, &doc_id, &tool_id, &execution_key, offset)
        })
        .await
        .map_err(|e| {
            crate::tool_output::ToolOutputError::Journal(crate::run_journal::JournalError::Io(
                std::io::Error::other(e.to_string()),
            ))
        })?
    }

    /// What this engine's runs are doing, for the Cloud runner heartbeat:
    /// turns in flight, those parked on a question, and runs whose turn ended
    /// with background work still live. A runaway subagent can't hold the
    /// machine forever: the idle reaper ends a parked run whose subagents
    /// fall silent.
    pub fn run_counts(&self) -> crate::runner::RunCounts {
        let (active, waiting) = {
            let statuses = lock(&self.inner.statuses);
            (
                statuses.values().filter(|s| is_active(s)).count(),
                statuses
                    .values()
                    .filter(|s| s.status == SessionStatus::AwaitingInput)
                    .count(),
            )
        };
        crate::runner::RunCounts {
            active,
            waiting,
            background: self.background_count()
                + self
                    .inner
                    .delegations
                    .get()
                    .map_or(0, |d| d.parents_expecting(Utc::now())),
        }
    }

    /// Chats whose turn has ended but whose runtime still runs background
    /// work (subagents, background shells).
    pub fn background_count(&self) -> usize {
        let parked: Vec<String> = lock(&self.inner.runs)
            .iter()
            .filter(|(_, run)| run.turn.background_live())
            .map(|(chat, _)| chat.clone())
            .collect();
        parked
            .iter()
            .filter(|chat| !self.turn_in_flight(chat))
            .count()
    }

    /// Chats with work running or pending: a turn in flight (or waiting on a
    /// question), or background work live after their turn ended.
    pub fn chats_with_work(&self) -> Vec<String> {
        let mut chats: std::collections::BTreeSet<String> = lock(&self.inner.statuses)
            .iter()
            .filter(|(_, session)| is_active(session))
            .map(|(chat, _)| chat.clone())
            .collect();
        chats.extend(
            lock(&self.inner.runs)
                .iter()
                .filter(|(_, run)| run.turn.background_live())
                .map(|(chat, _)| chat.clone()),
        );
        chats.into_iter().collect()
    }

    /// How many chats have a turn in flight (the Cloud runner heartbeat's
    /// `activeRuns`).
    pub fn active_count(&self) -> usize {
        lock(&self.inner.statuses)
            .values()
            .filter(|session| is_active(session))
            .count()
    }

    /// Any run currently working or blocked on input — the auto-updater's
    /// "don't restart from under a session" gate. Background subagents count:
    /// a restart would kill them with the child.
    pub fn any_active(&self) -> bool {
        lock(&self.inner.statuses).values().any(|s| {
            matches!(
                s.status,
                SessionStatus::Working | SessionStatus::AwaitingInput
            )
        }) || lock(&self.inner.runs)
            .values()
            .any(|r| r.voice_active.live())
    }

    /// A text prompt for `chat_id` would land in the mailbox of a live
    /// turn-boundary agent mid-turn. The agent reads it only after the turn,
    /// but a mailbox delivery writes the user message now — above the reply
    /// still streaming for the message before it. Such prompts belong in the
    /// visible queue. `request` = a Run that may differ from the live config
    /// (one the runtime adopts in place still lands in its mailbox; any other
    /// config restarts the runtime instead, which is no hold). A compaction's
    /// turn holds every prompt, so none reads as sent before it is over.
    pub fn defers_to_turn_end(
        &self,
        chat_id: &str,
        request: Option<(HarnessId, &RunRequest)>,
    ) -> bool {
        if !self.turn_in_flight(chat_id) {
            return false;
        }
        if lock(&self.inner.statuses)
            .get(chat_id)
            .is_some_and(|s| s.compacting)
        {
            return true;
        }
        let instructions = request.map(|_| self.inner.instructions_for(chat_id));
        let instance = request.and_then(|(id, _)| self.inner.chat_instance(chat_id, id));
        let launch = self.inner.instance_launch(instance.as_deref());
        let live = lock(&self.inner.runs).get(chat_id).map(|h| {
            (
                h.runtime_config.harness_id,
                h.steerable
                    && request.is_none_or(|(id, r)| {
                        let instructions = instructions.as_deref().unwrap_or_default();
                        h.runtime_config
                            .route(id, instance.as_deref(), r, instructions, launch.as_ref())
                            .is_some()
                    }),
            )
        });
        live.is_some_and(|(harness, routable)| routable && !self.steers_mid_turn(harness))
    }

    /// The harness of the chat's live run, while one is in flight.
    pub fn live_harness(&self, chat_id: &str) -> Option<HarnessId> {
        if !self.turn_in_flight(chat_id) {
            return None;
        }
        lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.harness_id)
    }

    /// Whether the chat's live turn (if one is in flight) already runs with
    /// `config`'s harness, model, reasoning, and model options — i.e., whether
    /// a queued row carrying `config` may steer into the live turn rather than
    /// waiting for or starting a fresh turn on the new configuration.
    pub fn live_run_matches_config(
        &self,
        chat_id: &str,
        config: &zeron_proto::ChatConfig,
    ) -> bool {
        if !self.turn_in_flight(chat_id) {
            return true;
        }
        let runs = lock(&self.inner.runs);
        let Some(handle) = runs.get(chat_id) else {
            return true;
        };
        let r = &handle.runtime_config.request;
        handle.runtime_config.harness_id == config.harness
            && r.model == config.model
            && r.reasoning == config.reasoning
            && r.model_options == config.model_options
    }

    /// Mark the provider-switch seam for a send about to run on `harness_id`
    /// now, with its message, rather than once the dispatch has replaced the
    /// outgoing provider's runtime (seconds later). Idempotent: the dispatch's
    /// own note finds the seam already written.
    pub fn note_provider_switch(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        doc: &ChatDocHandle,
        before_message_id: Option<&str>,
    ) {
        self.inner
            .note_provider_switch(chat_id, harness_id, doc, before_message_id);
    }

    /// Whether an accepted agent update gates the chat's live run, so a new
    /// prompt waits in the queue rather than joining that run's transcript.
    pub fn live_run_update_pending(&self, chat_id: &str) -> bool {
        let harness = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.harness_id);
        harness.is_some_and(|harness| self.inner.registry.update_pending(harness))
    }

    /// The chat's live run accepts steering into its mailbox.
    pub fn live_run_steerable(&self, chat_id: &str) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.steerable && !h.retiring.load(std::sync::atomic::Ordering::Acquire))
    }

    /// The last request dispatched for a chat (steer→new-turn fallback).
    pub fn last_request(&self, chat_id: &str) -> Option<RunRequest> {
        lock(&self.inner.last_requests).get(chat_id).cloned()
    }

    pub fn watch_prediction(
        &self,
        chat_id: &str,
    ) -> watch::Receiver<Option<crate::predictions::Prediction>> {
        if self
            .workspace()
            .is_some_and(|workspace| matches!(workspace.chat(chat_id), Ok(None)))
        {
            self.inner.predictions.forget(chat_id);
        }
        self.inner.predictions.watch(chat_id)
    }

    pub fn forget_prediction(&self, chat_id: &str) {
        self.inner.predictions.forget(chat_id);
    }

    pub fn prediction_settings(&self) -> crate::registry::PredictionSettings {
        self.inner.registry.prediction_settings()
    }

    pub fn set_prediction_settings(&self, settings: crate::registry::PredictionSettings) {
        self.inner
            .registry
            .set_prediction_settings(settings.clone());
        if !settings.enabled {
            self.inner.predictions.clear_all();
        }
        let chats: Vec<String> = lock(&self.inner.runs).keys().cloned().collect();
        for chat_id in chats {
            let on = self.inner.suggests_prompts(&chat_id);
            if let Some(run) = lock(&self.inner.runs).get(&chat_id) {
                run.turn.set_prompt_suggestions(on);
            }
        }
    }

    /// The chat's live output tokens/s; never persisted.
    pub fn watch_token_rate(&self, chat_id: &str) -> watch::Receiver<Option<u32>> {
        lock(&self.inner.token_rates)
            .entry(chat_id.to_string())
            .or_insert_with(LiveTokenRate::new)
            .tx
            .subscribe()
    }

    /// Subscribe to a chat's live event stream: returns the journal replay after
    /// `after_seq` plus a live receiver. Subscribe-then-replay ordering means overlap
    /// (dedupe by seq) rather than gaps.
    pub fn subscribe(
        &self,
        chat_id: &str,
        after_seq: u64,
    ) -> Result<(Vec<JournaledEvent>, broadcast::Receiver<JournaledEvent>), EngineError> {
        let rx = {
            let mut hubs = lock(&self.inner.hubs);
            hubs.entry(chat_id.to_string())
                .or_insert_with(|| broadcast::channel(1024).0)
                .subscribe()
        };
        let replay = self
            .inner
            .journal
            .replay(chat_id, after_seq)?
            .into_iter()
            .map(|(seq, event)| JournaledEvent { seq, event })
            .collect();
        Ok((replay, rx))
    }

    pub fn claude_memory_folder(&self, chat_id: &str) -> Option<(String, Option<String>)> {
        if let Some(known) = lock(&self.inner.memory_folders).get(chat_id) {
            return Some(known.clone());
        }
        for item in self.inner.journal.events_rev(chat_id).ok()? {
            match item.ok()? {
                (_, AgentEvent::MemoryFolder { path, config }) => {
                    let found = (path?, config);
                    lock(&self.inner.memory_folders).insert(chat_id.to_string(), found.clone());
                    return Some(found);
                }
                (_, AgentEvent::SessionStarted { .. }) => return None,
                _ => {}
            }
        }
        None
    }

    /// The full diff a tool result carried, read back from this host's run
    /// journal — the doc keeps only its stats. Subagent results are wrapped
    /// in the parent's journal (a subagent doc id names its parent, see
    /// [`subagent_doc_id`]), so the scan looks through the tag. `None` when
    /// this device never ran the chat (a remote peer's journal).
    pub fn journaled_tool_diff(&self, chat_id: &str, part_id: &str) -> Option<ToolDiff> {
        let chat_id = chat_id
            .split_once("--sub--")
            .map_or(chat_id, |(parent, _)| parent);
        let events = match self.inner.journal.replay(chat_id, 0) {
            Ok(events) => events,
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "journal scan for tool diff failed");
                return None;
            }
        };
        events.into_iter().rev().find_map(|(_, event)| {
            let event = match event {
                AgentEvent::Subagent { event, .. } => *event,
                other => other,
            };
            match event {
                AgentEvent::ToolResult {
                    id,
                    diff: Some(diff),
                    ..
                } if id == part_id => Some(diff),
                _ => None,
            }
        })
    }

    fn ensure_sidechat_active(&self, chat_id: &str) -> Result<(), EngineError> {
        if let Some(workspace) = self.inner.workspace()
            && let Some(chat) = workspace.chat(chat_id)?
            && chat.sidechat_expired(chrono::Utc::now())
        {
            return Err(EngineError::Other(
                "Sidechat expired after 24 hours. Create a new sidechat to continue.".into(),
            ));
        }
        Ok(())
    }

    /// Local experimental bootstrap. No Submit, empty user entry or title request.
    pub async fn start_idle(
        &self,
        chat_id: &str,
        request: RunRequest,
    ) -> Result<String, EngineError> {
        // A fresh explicit request may renew an identity-invalidated idle
        // process. Never interrupt a native delegated turn to recover voice.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let stale = lock(&self.inner.runs).get(chat_id).map(|run| {
                (
                    run.voice.as_ref().is_some_and(|v| v.invalidated()),
                    run.voice_active.live(),
                )
            });
            match stale {
                Some((true, false)) => {
                    if self.turn_in_flight(chat_id) {
                        return Err(EngineError::Other(
                            "identity changed during delegated work".into(),
                        ));
                    }
                    self.interrupt(chat_id).await?;
                    break;
                }
                Some((true, _)) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(EngineError::Other("voice cleanup in progress".into()));
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                _ => break,
            }
        }
        self.dispatch_inner(
            chat_id,
            HarnessId::Codex,
            request,
            None,
            false,
            0,
            None,
            true,
        )
        .await
    }

    pub(crate) fn take_voice_bridge(
        &self,
        chat_id: &str,
    ) -> Option<(
        zeron_harness::codex::realtime::RealtimeHandle,
        tokio::sync::broadcast::Receiver<zeron_proto::voice::VoiceEvent>,
        Arc<VoiceActivity>,
    )> {
        let mut runs = lock(&self.inner.runs);
        let run = runs.get_mut(chat_id)?;
        Some((
            run.voice.clone()?,
            run.voice.as_ref()?.events.subscribe(),
            run.voice_active.clone(),
        ))
    }

    /// Start (or route) a run for `chat_id`.
    ///
    /// - The user message entry is written to the doc immediately (id = `message_id`).
    /// - A live steerable run receives the prompt as its next turn via the mailbox
    ///   (zeron's persistent-session routing); otherwise any live run is interrupted
    ///   first — never two runtimes driving one chat.
    pub async fn dispatch(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        request: RunRequest,
        message_id: Option<String>,
    ) -> Result<String, EngineError> {
        self.dispatch_with(chat_id, harness_id, request, message_id, false, 0, None)
            .await
    }

    /// [`Self::dispatch`] with the retry markers: the startup-crash retry
    /// re-dispatches with `startup_retry = true`, which makes that attempt
    /// final (its own startup death surfaces instead of retrying again);
    /// `spawn_attempt` counts the transient start failures retried so far.
    /// A retry passes `stops_seen`, the user's Stop count its failed run
    /// started under (see `Inner::user_stops`): a Stop since, or a shutdown,
    /// ends the turn instead of starting it again.
    /// Boxed future: `drive_run` re-enters this for those retries, and the
    /// erasure breaks the opaque-type cycle the recursion would otherwise form.
    #[allow(clippy::too_many_arguments)]
    fn dispatch_with<'a>(
        &'a self,
        chat_id: &'a str,
        harness_id: HarnessId,
        request: RunRequest,
        message_id: Option<String>,
        startup_retry: bool,
        spawn_attempt: u8,
        stops_seen: Option<u64>,
    ) -> futures::future::BoxFuture<'a, Result<String, EngineError>> {
        Box::pin(self.dispatch_inner(
            chat_id,
            harness_id,
            request,
            message_id,
            startup_retry,
            spawn_attempt,
            stops_seen,
            false,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_inner(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        mut request: RunRequest,
        mut message_id: Option<String>,
        startup_retry: bool,
        spawn_attempt: u8,
        stops_seen: Option<u64>,
        idle: bool,
    ) -> Result<String, EngineError> {
        self.ensure_sidechat_active(chat_id)?;
        // Project-less chats store a home-relative cwd (the creating device
        // can't know the host's home); expand it here, on the host, where the
        // run spawns, creating a new chat's scratch folder.
        request.cwd = crate::repos::resolve_chat_cwd(&request.cwd, &self.inner.scratch_root())
            .map_err(EngineError::Other)?;
        self.inner
            .apply_native_policy(chat_id, harness_id, &mut request.disabled_tools);
        let chat = self
            .inner
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten());
        if chat.as_ref().is_some_and(|chat| chat.mission().is_some()) {
            request.plan = false;
        }
        // Native-only catalog entries have no portable file fallback. Reject
        // cross-harness delivery before recording or routing the user turn.
        zeron_proto::invocation::validate_harness_invocations(&request.prompt, harness_id)
            .map_err(EngineError::Other)?;
        // A revival reaching a chat that has a run again (a message sent
        // since boot): that run owns the chat, and reviving the old turn into
        // it would deliver the old request a second time. Checked again as
        // the run starts, under the run lock.
        if let Some(id) = &message_id
            && self.inner.reviving(chat_id, id)
            && lock(&self.inner.runs).contains_key(chat_id)
        {
            self.inner.drop_revival(chat_id, id);
            tracing::info!(chat = %chat_id, "auto-resume skipped: the chat moved on");
            return Ok(String::new());
        }
        // Host-owned fields are always stripped at common ingress and rebuilt
        // exclusively from trusted host state before routing, journaling, or
        // warm-start matching.
        request.mcp = None;
        request.extra_mcp.clear();
        request.system_instructions = None;
        request.disable_native_subagents = false;
        self.label_computer_chat(chat_id);
        let (harness, instance_id) = self.inner.resolve_for_chat(chat_id, harness_id)?;
        let launch = self.inner.instance_launch(instance_id.as_deref());
        if request.computer_control && !harness.computer_tools_reachable() {
            if !chat.as_ref().is_some_and(|chat| chat.delegation.is_some()) {
                self.note_computer_unreachable(chat_id, harness_id);
            }
            request.computer_control = false;
        }
        let mut turn_computer = request.computer_control;
        let live_computer = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.request.computer_control);
        if let Some(live) = live_computer
            && live != request.computer_control
            && harness.resume_supported() == Some(false)
        {
            if request.computer_control {
                self.note_computer_unavailable(chat_id, harness_id);
            }
            turn_computer = false;
            request.computer_control = live;
        }
        let instructions = self.inner.instructions_for(chat_id);
        // Code Mode is owned by this host's provider settings and stamped in
        // `drive_run`; normalize here so parked-session routing and mid-turn
        // guards go through `code_mode_changed`.
        request.code_mode = false;
        request.zeron_mcp_only = false;
        let routed = lock(&self.inner.runs).get(chat_id).map(|h| {
            (
                h.run_id.clone(),
                h.steerable && !h.retiring.load(std::sync::atomic::Ordering::Acquire),
                h.runtime_config.route(
                    harness_id,
                    instance_id.as_deref(),
                    &request,
                    &instructions,
                    launch.as_ref(),
                ),
                h.steer_tx.clone(),
                h.routed_steers.clone(),
                h.fork_history_sent.clone(),
                h.retiring.clone(),
                h.credential.clone(),
                h.binary.clone(),
                h.runtime_config.harness.clone(),
                h.side_chats_only,
                h.code_mode,
                h.zeron_mcp_only,
                h.delegation,
                h.extra_mcp_key.clone(),
                h.tools_mode,
            )
        });
        if let Some((
            run_id,
            steerable,
            route,
            steer_tx,
            ledger,
            history_sent,
            retiring,
            credential,
            binary,
            live_harness,
            side_chats_only,
            code_mode,
            zeron_mcp_only,
            delegation,
            extra_mcp_key,
            tools_mode,
        )) = routed
        {
            if idle {
                // No prompt rides an idle start, so nothing could carry an
                // in-place reconfiguration: only the runtime as is will do.
                return if route == Some(false) && harness_id == HarnessId::Codex {
                    Ok(run_id)
                } else {
                    Err(EngineError::Other("incompatible live runtime".into()))
                };
            }
            // A parked session started with another account (Cloud), from a
            // CLI binary since updated, or with native subagents, Code Mode,
            // tools transport (CLI vs sandboxed bridge), or direct extra MCP
            // servers since switched: replace it.
            let route = if self
                .credential_changed(chat_id, harness_id, credential.as_deref())
                .await
                || self
                    .binary_changed(chat_id, harness_id, live_harness, binary.as_deref())
                    .await
                || self.native_subagents_changed(chat_id, harness_id, side_chats_only)
                || self.code_mode_changed(chat_id, harness_id, code_mode)
                || self.zeron_mcp_only_changed(chat_id, harness_id, zeron_mcp_only)
                || self.delegation_changed(chat_id, delegation)
                || self.extra_mcp_changed(chat_id, harness_id, &request, &extra_mcp_key)
                || self.tools_mode_changed(chat_id, harness_id, &request, tools_mode)
            {
                None
            } else {
                route
            };
            let user_id = message_id.clone().unwrap_or_else(new_id);
            let mut bootstrap = None;
            let mut owed = Owed::default();
            let same_runtime = route.is_some();
            let reconfigure = route == Some(true);
            let accepted = if steerable && same_runtime {
                bootstrap =
                    self.warm_fork_history(chat_id, harness_id, &request.prompt, &history_sent);
                let delivered = bootstrap.as_deref().unwrap_or(&request.prompt);
                // Warm dispatch uses the same mailbox as explicit steering.
                // Register acceptance before a fast boundary can retire it.
                let message = SteerMessage {
                    // The mailbox is the harness's ear: a sidechat's prompt is
                    // wrapped here, while the doc entry and the ledger (which a
                    // dying run re-dispatches) keep the typed text. OpenCode
                    // must see the canonical selection before it decodes the
                    // provider command.
                    prompt: {
                        let (wrapped, took) = self.inner.harness_prompt(
                            chat_id,
                            harness_id,
                            delivered,
                            &user_id,
                            turn_computer,
                        );
                        owed = took;
                        let wrapped =
                            wrapped.map_or_else(|| delivered.to_owned(), |wrapped| wrapped.prompt);
                        if harness_id == HarnessId::Opencode {
                            wrapped
                        } else {
                            zeron_proto::invocation::harness_prompt(&wrapped, harness_id)
                        }
                    },
                    message_id: Some(user_id.clone()),
                    // Images ride the mailbox too: replacing the runtime just
                    // to inline them killed its background work.
                    attachments: request.attachments.clone(),
                    // A changed model/effort/option the live process adopts
                    // in place: replacing it killed its background work.
                    config: reconfigure.then(|| Box::new(request.clone())),
                };
                if let Ok(permit) = steer_tx.reserve().await {
                    self.reset_allowance(chat_id, &run_id);
                    // Commit the reserved slot atomically with the update
                    // marker. An accepted update releases the slot instead, and
                    // the prompt takes the fresh-run path behind the update.
                    self.inner
                        .registry
                        .while_update_clear(harness_id, || {
                            let mut pending = lock(&ledger);
                            pending.push_back(RoutedSteer {
                                prompt: request.prompt.clone(),
                                message_id: user_id.clone(),
                                attachments: request.attachments.clone(),
                                computer_control: turn_computer,
                                fork_history: bootstrap.is_some(),
                                after_stop: retiring.load(std::sync::atomic::Ordering::Acquire),
                                request: Some(Box::new(request.clone())),
                            });
                            permit.send(message);
                        })
                        .is_some()
                } else {
                    false
                }
            } else {
                false
            };
            if accepted {
                if reconfigure {
                    // The runtime runs this configuration from now on: later
                    // sends compare against it, and a re-dispatch of an
                    // orphaned steer starts from it.
                    if let Some(h) = lock(&self.inner.runs)
                        .get_mut(chat_id)
                        .filter(|h| h.run_id == run_id)
                    {
                        h.runtime_config.request = request.clone();
                    }
                    lock(&self.inner.last_requests).insert(chat_id.to_string(), request.clone());
                }
                let handle = self.doc_handle(chat_id)?;
                handle.write_user_message(&user_id, &request.prompt, now_ms())?;
                self.note_turn_start(chat_id, &request.cwd);
                if self.is_live(chat_id, &run_id) {
                    if bootstrap.is_some() {
                        history_sent.store(true, std::sync::atomic::Ordering::Release);
                    }
                    // Working BEFORE the lastMessageAt bump: both ride the
                    // workspace doc from this one peer, so causal order makes it
                    // impossible for an observer to hold [new message, old status]
                    // — that gap read as unseen-with-no-live-run = a phantom
                    // "completed" flash on every remote send (2026-07-31).
                    if !self.inner.awaits_person(chat_id, &run_id, None) {
                        self.set_status(chat_id, SessionStatus::Working, false);
                    }
                    self.inner.note_message(chat_id, &request.prompt);
                    return Ok(run_id);
                }
                // The run died around the send. If its exit drain already
                // claimed the entry, that re-dispatch owns the message —
                // otherwise reclaim it and fall through to a fresh run.
                let reclaimed = {
                    let mut ledger = lock(&ledger);
                    let before = ledger.len();
                    ledger.retain(|s| s.message_id != user_id);
                    ledger.len() != before
                };
                if !reclaimed {
                    self.inner.note_message(chat_id, &request.prompt);
                    return Ok(run_id);
                }
                // Keep the already-written doc entry's id for the fresh run
                // below (write_user_message dedupes by id).
                message_id = Some(user_id);
            }
            if !same_runtime {
                tracing::info!(
                    chat = %chat_id,
                    "restarting live harness to apply changed run configuration"
                );
            }
            // Mailbox closed (runtime mid-teardown / non-steering harness) or
            // the routed run died with the message reclaimed, or the launch
            // configuration changed: replace the runtime.
            self.inner.restore_owed(chat_id, owed);
            if !same_runtime {
                self.note_restart_ends_work(chat_id);
            }
            self.terminate(chat_id).await?;
        }

        // A Stop sent after this message cancelled it while it was on its
        // way: never start the stopped work again in a fresh runtime.
        if let Some(id) = &message_id
            && lock(&self.inner.cancelled_sends)
                .get_mut(chat_id)
                .is_some_and(|ids| ids.remove(id))
        {
            tracing::info!(chat = %chat_id, "message cancelled by a later Stop: not dispatched");
            return Ok(String::new());
        }
        tracing::debug!(target: "first_word", chat = %chat_id, "dispatch: fresh run");
        let handle = self.doc_handle(chat_id)?;
        let user_id = message_id.unwrap_or_else(new_id);
        let revival = {
            let mut revivals = lock(&self.inner.revivals);
            match revivals.get(chat_id) {
                Some(revival) if revival.message_id == user_id => revivals.remove(chat_id),
                _ => None,
            }
        };
        // A message the user sent breaks a chain of recovery revivals: only
        // consecutive revive-and-die-again cycles spend the budget.
        if !idle && revival.is_none() && !startup_retry && spawn_attempt == 0 {
            self.inner.journal.clear_resume_attempts(chat_id);
        }
        if !idle {
            handle.write_user_message(&user_id, &request.prompt, now_ms())?;
        }
        let credential = self.inner.registry.run_credential(harness_id, Some(chat_id)).await;
        let binary = {
            let harness = harness.clone();
            tokio::task::spawn_blocking(move || binary_identity(harness.as_ref()))
                .await
                .ok()
                .flatten()
        };
        let side_chats_only = self.inner.side_chats_only(chat_id, harness_id);
        let code_mode = self.inner.registry.code_mode(harness_id);
        let zeron_mcp_only = self.inner.zeron_mcp_only(harness_id);
        let delegation = self.inner.delegation(chat_id);

        // Engine-owned resume (zeron sessions.ts:736 — every dispatch read the
        // chat's stored harness session): callers always send `resume: None`;
        // the engine threads the chat's prior harness session back in so a new
        // process (app restart) continues the same harness conversation. The
        // startup-crash retry injects too — a stale id is the harness's
        // problem now (`session/load` falls back to `session/new` internally),
        // and starting the retry fresh silently dropped a good conversation.
        // An id the provider has rejected is skipped wherever it comes from.
        let mut resume_injected = false;
        if request.resume.is_none() {
            let live = |id: &String| !self.inner.resume_was_rejected(chat_id, id);
            request.resume = self
                .inner
                .resume_for(chat_id, &request.cwd, harness_id)
                .filter(live)
                .or_else(|| {
                    Inner::own_provider_session(handle.doc(), harness_id, &request.cwd).filter(live)
                });
            resume_injected = request.resume.is_some();
        }
        self.inner.inject_branch(chat_id, &mut request);
        // A client from before Auto reads an Auto chat's config as none and
        // sends its default, full access: the chat's own Auto holds.
        if request.access > AccessMode::AutoReview
            && self
                .inner
                .workspace()
                .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
                .and_then(|chat| chat.config)
                .is_some_and(|config| config.access == AccessMode::AutoReview)
        {
            request.access = AccessMode::AutoReview;
        }
        // A continuation only means something to the session that holds the
        // turn: a run starting fresh gets the original prompt.
        let revival = revival.map(|mut revival| {
            if request.resume.is_none() {
                revival.continuation = None;
            }
            revival
        });
        lock(&self.inner.last_requests).insert(chat_id.to_string(), request.clone());
        let title_instance = instance_id.as_ref().map(|_| harness.clone());
        let default_instance = instance_id.is_none();
        let review: crate::auto_review::Review = {
            let registry = self.inner.registry.clone();
            let instance = title_instance.clone();
            let folder = request.cwd.clone();
            let opening = request.prompt.clone();
            let doc = handle.clone();
            Arc::new(move |questions| {
                let latest = doc
                    .doc()
                    .read_entries()
                    .ok()
                    .and_then(|entries| {
                        entries
                            .iter()
                            .rev()
                            .find(|entry| entry.role == MessageRole::User)
                            .map(entry_text)
                    })
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| opening.clone());
                Box::pin(crate::auto_review::review(
                    registry.clone(),
                    harness_id,
                    instance.clone(),
                    questions,
                    folder.clone(),
                    latest,
                ))
            })
        };

        let RunSetup {
            handle: mut run,
            mut controls,
            engine_rx,
            cancel_rx,
        } = RunSetup::new(
            harness_id,
            instance_id,
            harness.clone(),
            &request,
            RunMode::Turn {
                steerable: harness.supports_steering(),
                credential,
                binary,
                side_chats_only,
                code_mode,
                zeron_mcp_only,
                delegation,
            },
            Some(review),
        );
        lock(&self.inner.goal_caps_unheld).remove(chat_id);
        if harness_id == HarnessId::ClaudeCode {
            controls.turn.set_goal(self.inner.goal_of(chat_id).is_some());
            if self.inner.goal_clear_owed(chat_id) {
                controls.turn.clear_goal();
            }
        } else {
            self.drop_goal(chat_id);
        }
        controls.hook_command = self.inner.hook_command(chat_id);
        run.extra_mcp_key = self.inner.expected_extra_mcp_key(harness_id, &request);
        run.tools_mode = self.inner.zeron_tools_mode(harness_id, &request);
        run.runtime_config.instructions = instructions;
        run.runtime_config.instance = launch;
        run.turn
            .set_prompt_suggestions(self.inner.suggests_prompts(chat_id));
        let run_computer = run.computer.clone();
        let fork_history_sent = run.fork_history_sent.clone();
        let run_id = run.run_id.clone();
        let voice_active = run.voice_active.clone();
        let turn = run.turn.clone();
        let started = run.started.clone();

        // A revival whose message is no longer the transcript's latest: the
        // user has sent another since, whose turn may already be over.
        let superseded = revival.is_some()
            && handle
                .doc()
                .read_entries()
                .unwrap_or_default()
                .iter()
                .rev()
                .find(|entry| entry.role == MessageRole::User)
                .is_some_and(|entry| entry.id != user_id);
        // Under the run lock, where a Stop looks for the run to stop and a
        // message sent meanwhile registers its own: a retry the user stopped
        // (or the shutdown overtook) while no run was live, and a revival a
        // newer message has taken the chat from, end here instead of starting.
        let mut runs = lock(&self.inner.runs);
        let stops = self.inner.user_stop_count(chat_id);
        let moved_on = superseded || (revival.is_some() && runs.contains_key(chat_id));
        let stopped = stops_seen.is_some_and(|seen| seen != stops);
        let shutting_down = stops_seen.is_some()
            && self
                .inner
                .shutting_down
                .load(std::sync::atomic::Ordering::Acquire);
        // A deleted chat takes no turn: a message queued behind the run its
        // delete ended, or a send that crossed the delete. (Checked under the
        // run lock: a delete after this finds the run below and ends it, see
        // `follow_chat_deletions`.)
        let deleted = self.inner.workspace().is_some_and(|ws| ws.chat_deleted(chat_id));
        if deleted {
            drop(runs);
            tracing::info!(chat = %chat_id, "run not started: the chat was deleted");
            return Ok(String::new());
        }
        if moved_on || stopped || shutting_down {
            drop(runs);
            if moved_on {
                tracing::info!(chat = %chat_id, "auto-resume skipped: the chat moved on");
            } else {
                tracing::info!(chat = %chat_id, stopped, "start retry abandoned");
                self.inner.abandon_retry(chat_id, shutting_down && !stopped);
            }
            return Ok(String::new());
        }
        // A new turn: a Stop's mark belongs to the one before it.
        if !idle {
            self.inner.journal.clear_user_stop(chat_id);
        }
        runs.insert(chat_id.to_string(), run);
        drop(runs);
        self.set_status(
            chat_id,
            if idle {
                SessionStatus::Idle
            } else {
                SessionStatus::Working
            },
            true,
        );
        // AFTER Working (same causal-order guarantee as the steer path): the
        // lastMessageAt bump must never be observable ahead of the live run.
        if !idle {
            self.inner.note_message(chat_id, &request.prompt);
            self.inner.predictions.clear(chat_id);
        }

        // Name the chat off the first prompt as soon as the agent answers —
        // not after the first exchange completes ("called New session for a
        // long time for no reason"; the titler only needs the prompt and
        // skips titled chats; the Done-time call below stays as the retry
        // for a failed generation). Not before the agent's first output:
        // the titling agent's own startup competed with this one's.
        let title = (!idle)
            .then(|| self.inner.titles.get().cloned())
            .flatten()
            .map(|titles| {
                crate::titles::TitleAfterFirstOutput::new(
                    titles,
                    chat_id,
                    harness_id,
                    title_instance,
                    &request.prompt,
                    &request.cwd,
                )
            });

        tokio::spawn(drive_run(
            self.inner.clone(),
            chat_id.to_string(),
            run_id.clone(),
            harness,
            request,
            handle.writer(),
            controls,
            engine_rx,
            cancel_rx,
            RunResumeState {
                idle,
                voice_active,
                user_message_id: user_id,
                resume_injected,
                startup_retry,
                computer: run_computer,
                turn_computer,
                spawn_attempt,
                revival,
                stops_seen: stops,
                fork_history_sent,
                started,
                default_instance,
            },
            turn,
            side_chats_only,
            code_mode,
            zeron_mcp_only,
            title,
        ));
        Ok(run_id)
    }

    fn label_computer_chat(&self, chat_id: &str) {
        let Some(computer) = self.inner.computer() else {
            return;
        };
        if let Some(title) = self
            .inner
            .workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .and_then(|chat| chat.title)
        {
            computer.set_chat_label(chat_id, Some(&title));
        }
    }

    fn harness_display_name(&self, chat_id: &str, harness_id: HarnessId) -> String {
        self.inner
            .resolve_for_chat(chat_id, harness_id)
            .map(|(harness, _)| harness.display_name().to_owned())
            .unwrap_or_else(|_| "This agent".into())
    }

    fn note_computer_unreachable(&self, chat_id: &str, harness_id: HarnessId) {
        let name = self.harness_display_name(chat_id, harness_id);
        let hint = format!(
            "{name} does not receive Zeron's Computer tools. Switch this chat to Claude, Codex or another agent that does to use Computer."
        );
        self.write_system_note(
            chat_id,
            "Computer is unavailable for this turn",
            Some(&hint),
        );
    }

    fn note_computer_unavailable(&self, chat_id: &str, harness_id: HarnessId) {
        let name = self.harness_display_name(chat_id, harness_id);
        let hint = format!(
            "{name} cannot reload its session, so Zeron cannot restart it with the Computer tools without losing the conversation. Start a new chat to use Computer with it."
        );
        self.write_system_note(
            chat_id,
            "Computer is unavailable for this turn",
            Some(&hint),
        );
    }

    /// Whether a session parked between turns started with a credential other
    /// than the one a run would use now (the Cloud account was switched, or
    /// its token rotated). Never mid-turn or with background work still
    /// running, and never on an unknown credential.
    async fn credential_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        started_with: Option<&str>,
    ) -> bool {
        // Mid-turn, or with background work (subagents, shells) still on it:
        // replacing the runtime would kill that work. The switch waits.
        if self.turn_in_flight(chat_id) || self.holds_background_work(chat_id) {
            return false;
        }
        match self.inner.registry.run_credential(harness_id, Some(chat_id)).await {
            Some(now) if Some(now.as_str()) != started_with => {
                tracing::info!(chat = %chat_id, harness = ?harness_id,
                    "credential changed; replacing the parked session");
                true
            }
            _ => false,
        }
    }

    /// Whether a session parked between turns runs a CLI binary other than
    /// the one a run would launch now (the CLI updated itself, or was updated
    /// outside zeron, since it started). Same guards as
    /// [`Self::credential_changed`]: never mid-turn, never with background
    /// work on it, never on an unknown binary.
    async fn binary_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        harness: Arc<dyn Harness>,
        started_with: Option<&str>,
    ) -> bool {
        let Some(started_with) = started_with else {
            return false;
        };
        if self.turn_in_flight(chat_id) || self.holds_background_work(chat_id) {
            return false;
        }
        // Resolving the CLI can probe candidates' versions (blocking).
        let now = tokio::task::spawn_blocking(move || binary_identity(harness.as_ref()))
            .await
            .ok()
            .flatten();
        match now {
            Some(now) if now != started_with => {
                tracing::info!(chat = %chat_id, harness = ?harness_id,
                    "agent CLI changed on disk; replacing the parked session");
                true
            }
            _ => false,
        }
    }

    /// Whether a session parked between turns launched with native subagents
    /// otherwise than a run would launch now (Settings → Providers). Same
    /// guards as [`Self::credential_changed`].
    fn native_subagents_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        started_side_chats_only: bool,
    ) -> bool {
        let side_chats_only = self.inner.side_chats_only(chat_id, harness_id);
        if started_side_chats_only == side_chats_only
            || self.turn_in_flight(chat_id)
            || self.holds_background_work(chat_id)
        {
            return false;
        }
        tracing::info!(chat = %chat_id, harness = ?harness_id,
            "native subagents switched; replacing the parked session");
        true
    }

    /// Whether a session parked between turns was told to delegate otherwise
    /// than a run would be now (Settings → General). Same guards as
    /// [`Self::credential_changed`].
    fn delegation_changed(&self, chat_id: &str, started: zeron_mcp::Delegation) -> bool {
        if started == self.inner.delegation(chat_id)
            || self.turn_in_flight(chat_id)
            || self.holds_background_work(chat_id)
        {
            return false;
        }
        tracing::info!(chat = %chat_id, "background delegation switched; replacing the parked session");
        true
    }

    /// Whether a session parked between turns launched with Code Mode
    /// otherwise than a run would launch now (Settings → Providers). Same
    /// guards as [`Self::credential_changed`].
    fn code_mode_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        started_code_mode: bool,
    ) -> bool {
        let code_mode = self.inner.registry.code_mode(harness_id);
        if started_code_mode == code_mode
            || self.turn_in_flight(chat_id)
            || self.holds_background_work(chat_id)
        {
            return false;
        }
        tracing::info!(chat = %chat_id, harness = ?harness_id,
            "code mode switched; replacing the parked session");
        true
    }

    /// Whether a session parked between turns launched with "Only Zeron's
    /// MCP servers" otherwise than a run would launch now (Settings →
    /// Providers). Same guards as [`Self::code_mode_changed`].
    fn zeron_mcp_only_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        started: bool,
    ) -> bool {
        if started == self.inner.zeron_mcp_only(harness_id)
            || self.turn_in_flight(chat_id)
            || self.holds_background_work(chat_id)
        {
            return false;
        }
        tracing::info!(chat = %chat_id, harness = ?harness_id,
            "MCP servers switched; replacing the parked session");
        true
    }

    fn extra_mcp_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        request: &RunRequest,
        started: &[u8; 32],
    ) -> bool {
        if self.turn_in_flight(chat_id) || self.holds_background_work(chat_id) {
            return false;
        }
        let current = self.inner.expected_extra_mcp_key(harness_id, request);
        if &current == started {
            return false;
        }
        tracing::info!(chat = %chat_id, "direct extra MCP servers changed; replacing the parked session");
        true
    }

    fn tools_mode_changed(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        request: &RunRequest,
        started: ZeronToolsMode,
    ) -> bool {
        let current = self.inner.zeron_tools_mode(harness_id, request);
        if current == started {
            return false;
        }
        tracing::info!(
            chat = %chat_id,
            harness = ?harness_id,
            ?started,
            ?current,
            "Zeron tools transport changed; replacing the runtime"
        );
        true
    }

    /// True when `request` would require replacing a live runtime's Zeron tool
    /// transport (e.g. Codex switching between `FullAccess`/CLI-only and
    /// `Supervised`/`CompactBridge`) while a turn or background work is active,
    /// so the turn must wait in the queue instead of running on the wrong transport
    /// or killing active background work.
    pub fn transport_restart_blocked_by_busy(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        request: &RunRequest,
    ) -> bool {
        if !self.turn_in_flight(chat_id) && !self.holds_background_work(chat_id) {
            return false;
        }
        let wanted = self.inner.zeron_tools_mode(harness_id, request);
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.tools_mode != wanted)
    }

    /// Same check for a queued row carrying `ChatConfig` while background work
    /// is active on an otherwise idle runtime.
    pub fn config_requires_transport_restart(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        access: zeron_proto::AccessMode,
    ) -> bool {
        lock(&self.inner.runs).get(chat_id).is_some_and(|h| {
            h.tools_mode
                != self.inner.zeron_tools_mode_for_access(
                    harness_id,
                    access,
                    h.runtime_config.request.computer_control,
                )
        })
    }

    /// A warm send's prompt with the fork's copied history in front, when the
    /// live provider session never received it (the fork's first turns were
    /// native commands) and no earlier send in this runtime carries it
    /// (`sent`). `None` = send the prompt as is.
    fn warm_fork_history(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        prompt: &str,
        sent: &std::sync::atomic::AtomicBool,
    ) -> Option<String> {
        if sent.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        let session = lock(&self.inner.harness_sessions)
            .get(chat_id)
            .map(|known| known.session_id.clone())
            .filter(|id| !id.is_empty());
        let handle = self.doc_handle(chat_id).ok()?;
        self.inner.fork_history_prompt(
            chat_id,
            handle.doc(),
            harness_id,
            prompt,
            None,
            ProviderSession::Continued(session.as_deref()),
        )
    }

    /// Push a steer prompt into the live run's mailbox. `NotSteerable` when no live
    /// steerable run exists — the caller (command executor) dispatches a new turn.
    pub async fn steer(
        &self,
        chat_id: &str,
        prompt: &str,
        attachments: &[String],
        message_id: Option<String>,
    ) -> Result<SteerOutcome, EngineError> {
        self.steer_with(chat_id, prompt, attachments, message_id, None)
            .await
    }

    /// The text-only mailbox cannot change a run's tool catalog, so a Computer flag mismatch is NotSteerable.
    pub async fn steer_with(
        &self,
        chat_id: &str,
        prompt: &str,
        attachments: &[String],
        message_id: Option<String>,
        computer_control: Option<bool>,
    ) -> Result<SteerOutcome, EngineError> {
        self.steer_at(
            chat_id,
            prompt,
            attachments,
            message_id,
            computer_control,
            now_ms(),
        )
        .await
    }

    pub(crate) async fn steer_at(
        &self,
        chat_id: &str,
        prompt: &str,
        attachments: &[String],
        message_id: Option<String>,
        computer_control: Option<bool>,
        issued_at: i64,
    ) -> Result<SteerOutcome, EngineError> {
        self.ensure_sidechat_active(chat_id)?;
        let target = lock(&self.inner.runs)
            .get(chat_id)
            .filter(|h| h.steerable && !h.retiring.load(std::sync::atomic::Ordering::Acquire))
            .filter(|h| {
                computer_control
                    .is_none_or(|flag| flag == h.runtime_config.request.computer_control)
            })
            .map(|h| {
                (
                    h.run_id.clone(),
                    h.runtime_config.harness_id,
                    h.steer_tx.clone(),
                    h.routed_steers.clone(),
                    h.runtime_config.request.computer_control,
                    h.fork_history_sent.clone(),
                    h.retiring.clone(),
                )
            });
        let Some((run_id, harness_id, steer_tx, ledger, run_computer, history_sent, retiring)) =
            target
        else {
            return Ok(SteerOutcome::NotSteerable);
        };
        zeron_proto::invocation::validate_harness_invocations(prompt, harness_id)
            .map_err(EngineError::Other)?;
        let user_id = message_id.unwrap_or_else(new_id);
        let turn_computer = computer_control.unwrap_or(run_computer);
        let bootstrap = self.warm_fork_history(chat_id, harness_id, prompt, &history_sent);
        let delivered = bootstrap.as_deref().unwrap_or(prompt);
        // A steer runs on the configuration live now; record it with the
        // message so a re-dispatch keeps it.
        let sent_with = self.last_request(chat_id).map(|mut request| {
            request.prompt = prompt.to_string();
            request.attachments = attachments.to_vec();
            Box::new(request)
        });
        let (wrapped, owed) =
            self.inner
                .harness_prompt(chat_id, harness_id, delivered, &user_id, turn_computer);
        let message = SteerMessage {
            // Held-queue release and queued sends reach the harness through
            // here without ever entering `dispatch`, so a sidechat's wrap has
            // to happen on this path too.
            prompt: {
                let wrapped =
                    wrapped.map_or_else(|| delivered.to_string(), |wrapped| wrapped.prompt);
                if harness_id == HarnessId::Opencode {
                    wrapped
                } else {
                    zeron_proto::invocation::harness_prompt(&wrapped, harness_id)
                }
            },
            message_id: Some(user_id.clone()),
            attachments: attachments.to_vec(),
            config: None,
        };
        // Saturation is backpressure, not a dead runtime. Waiting for room
        // preserves the live process and every accepted message in a burst.
        let Ok(permit) = steer_tx.reserve().await else {
            self.inner.restore_owed(chat_id, owed);
            return Ok(SteerOutcome::NotSteerable);
        };
        let accepted = self.inner.registry.while_update_clear(harness_id, || {
            // Serialize mailbox acceptance with confirmation and Done-time
            // inspection: a fast consumer must never outrun its ledger entry.
            // The update marker is checked in the same critical section, so an
            // accepted update releases the reserved slot instead.
            let mut pending = lock(&ledger);
            pending.push_back(RoutedSteer {
                prompt: prompt.to_string(),
                message_id: user_id.clone(),
                attachments: attachments.to_vec(),
                computer_control: turn_computer,
                fork_history: bootstrap.is_some(),
                after_stop: retiring.load(std::sync::atomic::Ordering::Acquire),
                request: sent_with,
            });
            permit.send(message);
        });
        if accepted.is_none() {
            self.inner.restore_owed(chat_id, owed);
            return Ok(SteerOutcome::DeferredByUpdate);
        }
        let handle = self.doc_handle(chat_id)?;
        handle.write_user_message(&user_id, prompt, issued_at.min(now_ms()))?;
        // A routed steer is a turn too. Fired here (not only on the confirmed
        // path) — a reclaim falls back to dispatch, which just re-snapshots.
        if let Some(request) = self.last_request(chat_id) {
            self.note_turn_start(chat_id, &request.cwd);
        }
        if self.is_live(chat_id, &run_id) {
            if bootstrap.is_some() {
                history_sent.store(true, std::sync::atomic::Ordering::Release);
            }
            if !self.inner.awaits_person(chat_id, &run_id, None) {
                self.set_status(chat_id, SessionStatus::Working, false);
            }
            self.inner.note_message(chat_id, prompt);
            return Ok(SteerOutcome::Accepted);
        }
        // The run died around the send. Exit drain claimed the entry → its
        // re-dispatch owns the message; still ours → reclaim and report
        // NotSteerable so the executor falls back to a fresh dispatch
        // (same message id — the doc entry dedupes).
        let reclaimed = {
            let mut ledger = lock(&ledger);
            let before = ledger.len();
            ledger.retain(|s| s.message_id != user_id);
            ledger.len() != before
        };
        if reclaimed {
            self.inner.restore_owed(chat_id, owed);
            return Ok(SteerOutcome::NotSteerable);
        }
        self.inner.note_message(chat_id, prompt);
        Ok(SteerOutcome::Accepted)
    }

    /// Whether a steer for the chat would stop its turn first: a tool call
    /// is open (a command running, a wait) in a live turn whose runtime
    /// stops turns in place and opted in ([`Harness::steer_stops_tool`]).
    /// Never while the agent waits on a question: answering it is the way
    /// on.
    pub fn steer_stops_tool(&self, chat_id: &str) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        if !self.turn_in_flight(chat_id) {
            return false;
        }
        lock(&self.inner.runs).get(chat_id).is_some_and(|h| {
            h.steer_stops_tool
                && h.steerable
                && h.started.load(Acquire)
                && !h.retiring.load(Acquire)
                && h.open_tools.load(Acquire) > 0
                && lock(&h.pending_inputs).is_empty()
        })
    }

    pub(crate) fn steer_stops_turn(&self, chat_id: &str, prompt: &str) -> bool {
        zeron_proto::agent_messages::agent_message_sender(prompt).is_none()
            && self.steer_stops_tool(chat_id)
    }

    /// An explicit steer, read by the agent at once. While a tool call is
    /// open ([`Self::steer_stops_tool`]) the turn is stopped in place first:
    /// the foreground call ends, the runtime and its background work (shells,
    /// terminals, agents) stay, and the prompt starts the next turn in that
    /// same runtime. Steers sent earlier that the stop cancelled go first,
    /// under their own ids. When the stop doesn't settle the turn may never
    /// read its mailbox, so the steer waits for the turn to end
    /// ([`SteerOutcome::WaitsForTurnEnd`]). Otherwise it is an ordinary steer
    /// ([`Self::steer_at`]), read at the next step boundary. Nothing here
    /// tears a runtime down.
    ///
    /// A message from another chat never stops the turn: Claude Code words
    /// every interrupt as the person rejecting the tool call and telling the
    /// agent to stop and wait, so the agent would take the other chat's
    /// message as an order to stop. It waits for the step boundary instead.
    pub(crate) async fn steer_now(
        &self,
        chat_id: &str,
        prompt: &str,
        attachments: Vec<String>,
        message_id: Option<String>,
        computer_control: Option<bool>,
        issued_at: i64,
    ) -> Result<SteerOutcome, EngineError> {
        if self.steer_stops_turn(chat_id, prompt) {
            match self.stop_turn_keeping_runtime(chat_id).await {
                TurnStop::Unsettled => return Ok(SteerOutcome::WaitsForTurnEnd),
                TurnStop::NotStopped => {}
                TurnStop::Stopped => {
                    let earlier = lock(&self.inner.runs)
                        .get(chat_id)
                        .map(|h| std::mem::take(&mut *lock(&h.redeliver)))
                        .unwrap_or_default();
                    for steer in earlier {
                        let outcome = self
                            .steer_at(
                                chat_id,
                                &steer.prompt,
                                &steer.attachments,
                                Some(steer.message_id),
                                None,
                                now_ms(),
                            )
                            .await?;
                        if outcome != SteerOutcome::Accepted {
                            tracing::warn!(chat = %chat_id, ?outcome, "an earlier steer didn't go again after the stop");
                        }
                    }
                }
            }
        }
        self.steer_at(
            chat_id,
            prompt,
            &attachments,
            message_id,
            computer_control,
            issued_at,
        )
        .await
    }

    /// End the in-flight turn in place for a steer, keeping the runtime and
    /// its background work. Unlike [`Self::stop_turn`] it never falls back
    /// to tearing the runtime down.
    async fn stop_turn_keeping_runtime(&self, chat_id: &str) -> TurnStop {
        use std::sync::atomic::Ordering::{AcqRel, Acquire, Release};
        const STOP_SETTLE: std::time::Duration = std::time::Duration::from_secs(15);
        let target = lock(&self.inner.runs)
            .get(chat_id)
            .filter(|h| {
                h.stops_turn_in_place && h.started.load(Acquire) && !h.retiring.load(Acquire)
            })
            .map(|h| {
                (
                    h.run_id.clone(),
                    h.turn.clone(),
                    h.redeliver_on_stop.clone(),
                )
            });
        let Some((run_id, turn, redeliver_on_stop)) = target else {
            return TurnStop::NotStopped;
        };
        if !self.turn_in_flight(chat_id) {
            return TurnStop::NotStopped;
        }
        // The stopped turn is replaced, not crashed: never revived.
        self.note_user_stop(chat_id);
        redeliver_on_stop.store(true, Release);
        turn.stop_turn();
        let deadline = tokio::time::Instant::now() + STOP_SETTLE;
        while tokio::time::Instant::now() < deadline {
            if !self.is_live(chat_id, &run_id) {
                return TurnStop::NotStopped;
            }
            if !self.turn_in_flight(chat_id) {
                return TurnStop::Stopped;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Not settled: a late stop clears its steers as any stop does.
        redeliver_on_stop.swap(false, AcqRel);
        tracing::warn!(chat = %chat_id, "a steer's turn stop did not settle; it waits for the turn");
        TurnStop::Unsettled
    }

    /// A Stop acting now cancels these messages, sent before it but still
    /// on their way: one that reaches dispatch after the runtime went down
    /// is dropped rather than run in a fresh runtime.
    pub fn cancel_sent_messages(&self, chat_id: &str, message_ids: Vec<String>) {
        if message_ids.is_empty() {
            return;
        }
        lock(&self.inner.cancelled_sends)
            .entry(chat_id.to_string())
            .or_default()
            .extend(message_ids);
    }

    pub fn uncancel_sent_message(&self, chat_id: &str, message_id: &str) {
        if let Some(ids) = lock(&self.inner.cancelled_sends).get_mut(chat_id) {
            ids.remove(message_id);
        }
    }

    pub fn working_chats(&self, harnesses: Option<&[HarnessId]>) -> Vec<String> {
        let working: Vec<String> = lock(&self.inner.statuses)
            .values()
            .filter(|session| session.status == SessionStatus::Working)
            .map(|session| session.chat_id.clone())
            .collect();
        let runs = lock(&self.inner.runs);
        working
            .into_iter()
            .filter(|chat_id| {
                harnesses.is_none_or(|harnesses| {
                    runs.get(chat_id)
                        .is_some_and(|run| harnesses.contains(&run.runtime_config.harness_id))
                })
            })
            .collect()
    }

    pub async fn interrupt(&self, chat_id: &str) -> Result<bool, EngineError> {
        self.note_user_stop(chat_id);
        self.terminate(chat_id).await
    }

    /// A Stop from the user, noted before it looks for the run to stop: it
    /// is counted (see `Inner::user_stops`), and the turn it stops is no
    /// longer the shutdown's to revive — nor the next boot's: the stopped
    /// run can take seconds to settle and close its journal, and an engine
    /// that dies in between must not read the stopped turn as a crashed one
    /// ([`RunJournal::note_user_stop`]; cleared when the journal closes the
    /// turn, or the next turn starts).
    fn note_user_stop(&self, chat_id: &str) {
        *lock(&self.inner.user_stops)
            .entry(chat_id.to_string())
            .or_default() += 1;
        let live = if let Some(run) = lock(&self.inner.runs).get(chat_id) {
            run.shutdown_cut
                .store(false, std::sync::atomic::Ordering::Release);
            true
        } else {
            false
        };
        if live && self.turn_in_flight(chat_id) {
            self.inner.journal.note_user_stop(chat_id);
        }
    }

    /// End the in-flight turn so another prompt can take its place ("send
    /// now"), keeping the runtime and its background work. Its streaming
    /// entry is stamped `aborted`; this waits (bounded) for that settlement
    /// so callers observe a consistent doc. Returns whether there was a turn
    /// (or runtime) to stop.
    ///
    /// A driver that [`Harness::stops_turn_in_place`] ends only the turn: the
    /// runtime parks with its background work — subagents, background shells
    /// — still running, and the next prompt routes into it. Drivers without
    /// that, runs whose harness has not started yet, and stops that do not
    /// settle fall back to [`Self::terminate`].
    pub async fn stop_turn(&self, chat_id: &str) -> Result<bool, EngineError> {
        const STOP_SETTLE: std::time::Duration = std::time::Duration::from_secs(15);
        self.note_user_stop(chat_id);
        let target = lock(&self.inner.runs)
            .get(chat_id)
            .filter(|h| {
                h.stops_turn_in_place && h.started.load(std::sync::atomic::Ordering::Acquire)
            })
            .map(|h| (h.run_id.clone(), h.turn.clone(), h.pending_inputs.clone()));
        let Some((run_id, turn, pending)) = target else {
            return self.terminate(chat_id).await;
        };
        if !self.turn_in_flight(chat_id) {
            return Ok(false); // parked between turns: nothing to stop
        }
        // Unpark questions first: the stopped turn can never be answered.
        let parked: Vec<_> = lock(&pending).drain().map(|(_, input)| input.tx).collect();
        for tx in parked {
            let _ = tx.send(Vec::new());
        }
        turn.stop_turn();
        let deadline = tokio::time::Instant::now() + STOP_SETTLE;
        while tokio::time::Instant::now() < deadline {
            if !self.is_live(chat_id, &run_id) || !self.turn_in_flight(chat_id) {
                return Ok(true);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tracing::warn!(chat = %chat_id, "turn stop did not settle; tearing the runtime down");
        self.terminate(chat_id).await
    }

    /// Tear the chat's live runtime down (protocol interrupt, then the
    /// child). The run settles with a synthetic `Done{interrupted}` and its
    /// streaming entry stamped `aborted`; this waits (bounded) for that
    /// settlement. Background work the runtime held dies with it.
    pub async fn terminate(&self, chat_id: &str) -> Result<bool, EngineError> {
        let target = lock(&self.inner.runs).get(chat_id).map(|h| {
            h.computer.revoked.store(true, Ordering::Release);
            (
                h.run_id.clone(),
                h.interrupt_token.clone(),
                h.cancel.clone(),
                h.pending_inputs.clone(),
                h.routed_steers.clone(),
                h.retiring.clone(),
            )
        });
        let Some((run_id, token, cancel, pending, ledger, retiring)) = target else {
            return Ok(false);
        };
        // From here the runtime takes no prompt: a send now starts a fresh
        // runtime, and one that raced into this mailbox is re-dispatched.
        {
            let _order = lock(&ledger);
            retiring.store(true, std::sync::atomic::Ordering::Release);
        }
        // Publish cancellation BEFORE waking the harness. Otherwise a fast
        // EOF after token.cancel() can beat this watch notification and be
        // classified as an error instead of an interrupted turn.
        let _ = cancel.send(true);
        // Unpark questions before harness teardown, which can await them.
        let parked: Vec<_> = lock(&pending).drain().map(|(_, input)| input.tx).collect();
        for tx in parked {
            let _ = tx.send(Vec::new());
        }
        // Harness-level interrupt (protocol + child teardown) …
        token.cancel();
        // Bounded settle wait (the run task appends Done + stamps `aborted`).
        for _ in 0..500 {
            if !self.is_live(chat_id, &run_id) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        Ok(true)
    }

    /// Compact the chat's harness-side context in place.
    ///
    /// Not a turn: no user entry, no assistant entry, nothing journaled. On
    /// success exactly one `system` entry is appended and the context meter is
    /// reset to the harness's post-compaction measurement. The compaction
    /// occupies the chat's run slot and reports the chat Working for its whole
    /// duration, so nothing dispatches underneath it and held queue rows stay
    /// held until the next real turn.
    pub async fn compact(
        &self,
        chat_id: &str,
        focus: Option<String>,
    ) -> Result<CompactOutcome, EngineError> {
        self.compact_noting(chat_id, focus, COMPACTED_NOTE).await
    }

    pub async fn compact_idle(&self, chat_id: &str) -> Result<CompactOutcome, EngineError> {
        self.compact_noting(chat_id, None, COMPACTED_IDLE_NOTE)
            .await
    }

    /// False when the compaction was stopped: whoever stopped it decides what runs next.
    pub(crate) async fn compact_before_resume(&self, chat_id: &str) -> bool {
        let settings = self.inner.registry.compaction_settings();
        let tokens = self
            .doc_handle(chat_id)
            .ok()
            .and_then(|handle| handle.doc().context_usage())
            .and_then(|usage| usage.tokens);
        if !settings.enabled
            || !settings.before_resume
            || !self.auto_compacts(chat_id)
            || tokens.is_none_or(|tokens| tokens < settings.min_tokens)
        {
            return true;
        }
        let resumes = match self
            .compact_noting(
                chat_id,
                Some(LIMIT_RESET_FOCUS.into()),
                zeron_proto::compaction::COMPACTED_AT_LIMIT_RESET,
            )
            .await
        {
            Ok(outcome) => {
                tracing::info!(chat = %chat_id, compacted = outcome.compacted, "compaction before the limit resume ran");
                true
            }
            Err(err) => {
                tracing::info!(chat = %chat_id, error = %err, "compaction before the limit resume did not run");
                err.to_string() != COMPACTION_INTERRUPTED
            }
        };
        // A compaction inside a parked run reports before that run settles back to Idle.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while resumes && self.turn_in_flight(chat_id) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        resumes
    }

    /// The reminder a Claude Code PostToolUse hook hands the running turn, if one is due.
    pub fn mid_turn_nudge(&self, chat_id: &str) -> Option<String> {
        self.inner.mid_turn_nudge(chat_id)
    }

    /// What a Claude Code compaction keeps, handed to it by a PreCompact hook: facts only, since
    /// the summarizer distrusts instructions the person did not give.
    pub fn pre_compact_note(&self, chat_id: &str) -> Option<String> {
        let mut lines = Vec::new();
        if let Some(text) = self.inner.last_user_text(chat_id) {
            lines.push(format!("- The person's last message, word for word: {text}"));
        }
        lines.extend(self.inner.kept_state(chat_id));
        (!lines.is_empty()).then(|| format!("Keep in the summary:\n{}", lines.join("\n")))
    }

    pub fn request_compact(
        &self,
        chat_id: &str,
        focus: Option<String>,
        continue_with: Option<String>,
    ) -> Result<CompactQueued, EngineError> {
        let (harness_id, _) = self.compaction_request(chat_id)?;
        let (harness, _) = self.inner.resolve_for_chat(chat_id, harness_id)?;
        if harness.compaction() == Compaction::None {
            return Err(EngineError::Other(format!(
                "{} does not support compaction",
                harness.display_name()
            )));
        }
        let (background_tasks, running_subagents) = self.inner.background_work(chat_id);
        if !harness.compacts_in_place() && background_tasks + running_subagents as usize > 0 {
            return Err(EngineError::Other(BACKGROUND_WORK_REFUSAL.into()));
        }
        let trimmed = |text: Option<String>| {
            text.map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        let after_user = self
            .inner
            .doc_host()
            .ok_or_else(|| EngineError::Other("doc host not ready".into()))?
            .last_user_entry(chat_id)?;
        lock(&self.inner.compact_owed).remove(chat_id);
        let replaced = self.inner.edit_agent_compacts(|compacts| {
            compacts.insert(
                chat_id.to_string(),
                AgentCompact {
                    focus: trimmed(focus),
                    continue_with: trimmed(continue_with),
                    after_user,
                },
            )
        });
        self.inner
            .set_compact_plan(chat_id, Some(zeron_proto::CompactPlan::Agent));
        Ok(CompactQueued {
            replaced: replaced.is_some(),
            background_tasks,
            running_subagents,
        })
    }

    /// After a restart: a chat whose agent asked for a compaction that never
    /// ran has no status row yet, and auto_compact only sees settled rows.
    pub(crate) fn surface_waiting_agent_compacts(&self) {
        let waiting: Vec<String> = lock(&self.inner.agent_compacts).keys().cloned().collect();
        for chat_id in waiting {
            if !lock(&self.inner.statuses).contains_key(&chat_id) {
                self.inner.set_status(&chat_id, SessionStatus::Idle, false);
            }
            self.inner
                .set_compact_plan(&chat_id, Some(zeron_proto::CompactPlan::Agent));
        }
    }

    /// A restart leaves a chat without a status row; an idle one on a warm cache, or one holding a goal, gets its stored row back with no registry write.
    pub(crate) fn surface_idle_chats(
        &self,
        warm: impl Fn(&zeron_proto::SessionStats, u64) -> bool,
    ) {
        let Some(rows) = self
            .inner
            .workspace()
            .and_then(|workspace| workspace.read_sessions().ok())
        else {
            return;
        };
        let since = Utc::now() - chrono::Duration::hours(1);
        let mut surfaced = false;
        for row in rows {
            if row.device_id != self.inner.device_id {
                continue;
            }
            let goal = row.goal.is_some();
            if goal && (self.inner.goal_clear_owed(&row.chat_id) || self.inner.goal_chat_left(&row.chat_id)) {
                self.inner.update_goal(&row.chat_id, |goal| *goal = None);
                continue;
            }
            if row.compacting
                || row.status != SessionStatus::Idle && !(goal && row.status == SessionStatus::Errored)
                || !goal
                    && (row.updated_at < since
                        || !self
                            .cache_state(&row.chat_id)
                            .is_some_and(|(stats, tokens)| warm(&stats, tokens)))
            {
                continue;
            }
            lock(&self.inner.statuses)
                .entry(row.chat_id.clone())
                .or_insert_with(|| {
                    surfaced = true;
                    Session {
                        held_by_subagents: false,
                        running_subagents: 0,
                        running_subagent_models: Vec::new(),
                        background_tasks: Vec::new(),
                        waiting: None,
                        compact_hold: None,
                        ..row
                    }
                });
        }
        if surfaced {
            let mut list: Vec<Session> = lock(&self.inner.statuses).values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.inner.sessions_tx.send_replace(list);
        }
    }

    /// Swaps in `reason` so the declined compaction's note rides the auto-continue.
    pub(crate) fn take_unsent_continue(&self, chat_id: &str, reason: Option<String>) -> bool {
        let mut owed = lock(&self.inner.compact_owed);
        let unsent = owed.remove(chat_id).is_some();
        if unsent && let Some(reason) = reason {
            owed.insert(chat_id.to_string(), reason);
        }
        unsent
    }

    /// A stopped turn's queued compaction and continueWith go with it, or they would restart the work.
    pub(crate) fn cancel_agent_compact(&self, chat_id: &str) {
        self.inner
            .cancel_agent_compact(chat_id, "this turn was stopped");
    }

    pub(crate) fn note_chat_move(&self, chat_id: &str, note: ChatMoveNote) {
        let mut moves = lock(&self.inner.chat_moves);
        moves.insert(chat_id.to_string(), note);
        self.inner.journal.save_chat_moves(&moves);
    }

    pub(crate) fn chat_move_note(&self, chat_id: &str) -> Option<ChatMoveNote> {
        lock(&self.inner.chat_moves).get(chat_id).cloned()
    }

    pub(crate) fn chat_move_notes(&self) -> Vec<(String, ChatMoveNote)> {
        lock(&self.inner.chat_moves)
            .iter()
            .map(|(chat_id, note)| (chat_id.clone(), note.clone()))
            .collect()
    }

    pub(crate) fn drop_chat_move(&self, chat_id: &str, pending_only: bool) -> Option<ChatMoveNote> {
        let mut moves = lock(&self.inner.chat_moves);
        if pending_only && moves.get(chat_id).is_none_or(|note| note.moving) {
            return None;
        }
        let dropped = moves.remove(chat_id);
        if dropped.is_some() {
            self.inner.journal.save_chat_moves(&moves);
        }
        dropped
    }

    pub(crate) fn resume_chat_moves_once(&self) -> bool {
        !self
            .inner
            .chat_moves_resumed
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    pub(crate) fn agent_compact_waiting(&self, chat_id: &str) -> bool {
        lock(&self.inner.agent_compacts).contains_key(chat_id)
    }

    fn agent_compact_busy(&self, chat_id: &str) -> bool {
        self.turn_in_flight(chat_id) || lock(&self.inner.compacting).contains(chat_id)
    }

    async fn agent_compact_due(&self, chat_id: &str, request: &AgentCompact) -> bool {
        if lock(&self.inner.agent_compacts).get(chat_id) != Some(request)
            || self.agent_compact_busy(chat_id)
        {
            return false;
        }
        let since = match self.inner.doc_host() {
            Some(host) => host
                .since_user(chat_id, request.after_user.as_deref())
                .await
                .unwrap_or(Since::Newer),
            None => Since::Newer,
        };
        match since {
            Since::Quiet => true,
            // Its dispatch cancels the request and tells the agent.
            Since::Queued => false,
            Since::Newer => {
                self.inner
                    .drop_agent_compact(chat_id, request, "a newer message reached you");
                tracing::info!(chat = %chat_id, "agent compaction dropped: a newer message reached the chat");
                false
            }
        }
    }

    pub(crate) async fn compact_for_agent(
        &self,
        chat_id: &str,
    ) -> Result<Option<(AgentCompactRun, AgentCompact)>, EngineError> {
        let Some(request) = lock(&self.inner.agent_compacts).get(chat_id).cloned() else {
            return Ok(None);
        };
        if !self.agent_compact_due(chat_id, &request).await {
            return Ok(None);
        }
        if self.restart_ends_work(chat_id, self.compacts_in_place(chat_id)) {
            let reason = format!("Your compaction did not run. {BACKGROUND_WORK_REFUSAL}");
            return Ok(Some((
                self.decline_agent_compact(chat_id, &request, reason),
                request,
            )));
        }
        if let Some(text) = &request.continue_with {
            lock(&self.inner.compact_owed).insert(chat_id.to_string(), unsent_note(text));
        }
        let ran = self
            .compact_noting(chat_id, request.focus.clone(), COMPACTED_AGENT_NOTE)
            .await;
        if ran.is_err() {
            lock(&self.inner.compact_owed).remove(chat_id);
        }
        match ran {
            Ok(outcome) => {
                if self
                    .inner
                    .edit_agent_compacts(|compacts| compacts.remove(chat_id))
                    .is_some()
                {
                    self.inner.set_compact_plan(chat_id, None);
                }
                lock(&self.inner.agent_compacted).insert(chat_id.to_string());
                Ok(Some((AgentCompactRun::Compacted(outcome), request)))
            }
            Err(_) if self.agent_compact_busy(chat_id) => Ok(None),
            Err(err) => {
                self.inner
                    .edit_agent_compacts(|compacts| compacts.remove(chat_id));
                self.inner.set_compact_plan(chat_id, None);
                let note = self.doc_handle(chat_id).and_then(|handle| {
                    Ok(handle.write_system_note(
                        &new_id(),
                        "The agent's compaction did not run",
                        Some(&err.to_string()),
                        now_ms(),
                    )?)
                });
                if let Err(note_err) = note {
                    tracing::warn!(chat = %chat_id, error = %note_err, "compaction note write failed");
                }
                Err(err)
            }
        }
    }

    fn decline_agent_compact(
        &self,
        chat_id: &str,
        request: &AgentCompact,
        reason: String,
    ) -> AgentCompactRun {
        self.inner
            .edit_agent_compacts(|compacts| compacts.remove(chat_id));
        self.inner.set_compact_plan(chat_id, None);
        let note = match &request.continue_with {
            Some(text) => format!("{reason} {}", unsent_note(text)),
            None => reason.clone(),
        };
        lock(&self.inner.compact_owed).insert(chat_id.to_string(), note);
        AgentCompactRun::Declined(reason)
    }

    /// Whether the chat's harness compacts inside its live run, leaving
    /// background shells and sub-agents running.
    pub(crate) fn compacts_in_place(&self, chat_id: &str) -> bool {
        self.compaction_harness(chat_id)
            .is_some_and(|harness| harness.compacts_in_place())
    }

    fn compaction_harness(&self, chat_id: &str) -> Option<Arc<dyn Harness>> {
        self.compaction_request(chat_id)
            .ok()
            .and_then(|(harness_id, _)| self.inner.resolve_for_chat(chat_id, harness_id).ok())
            .map(|(harness, _)| harness)
    }

    pub(crate) fn set_compact_plan(&self, chat_id: &str, plan: Option<zeron_proto::CompactPlan>) {
        self.inner.set_compact_plan(chat_id, plan);
    }

    pub(crate) fn set_compact_hold(&self, chat_id: &str, hold: Option<zeron_proto::CompactHold>) {
        self.inner.set_compact_hold(chat_id, hold);
    }

    pub(crate) fn cache_state(&self, chat_id: &str) -> Option<(zeron_proto::SessionStats, u64)> {
        let handle = self.doc_handle(chat_id).ok()?;
        let doc = handle.doc();
        Some((doc.session_stats()?, doc.context_usage()?.tokens?))
    }

    async fn compact_noting(
        &self,
        chat_id: &str,
        focus: Option<String>,
        label: &'static str,
    ) -> Result<CompactOutcome, EngineError> {
        let started = Some(std::time::Instant::now());
        if let Some(why) = self.inner.doc_host().and_then(|host| host.moved_away(chat_id)) {
            return Err(EngineError::Other(why));
        }
        {
            let mut pending = lock(&self.inner.compacting);
            if pending.contains(chat_id) {
                return Err(EngineError::Other(
                    "Context compaction is already in progress.".into(),
                ));
            }
            if self.turn_in_flight(chat_id) {
                return Err(EngineError::Other("Chat is busy".into()));
            }
            if lock(&self.inner.compaction_timed_out).contains(chat_id) {
                return Err(EngineError::Other(
                    "Context compaction timed out — send a message before trying again.".into(),
                ));
            }
            pending.insert(chat_id.to_string());
        }
        let mut reservation = CompactionReservation {
            inner: self.inner.clone(),
            chat_id: chat_id.to_string(),
            run_id: None,
        };

        let (harness_id, mut request) = self.compaction_request(chat_id)?;
        let (harness, instance_id) = self.inner.resolve_for_chat(chat_id, harness_id)?;
        let compaction = harness.compaction();
        let focus = focus
            .map(|focus| focus.trim().to_string())
            .filter(|focus| !focus.is_empty());
        let note = CompactionNote {
            label,
            started,
            focus: focus.clone(),
        };
        match &compaction {
            Compaction::None => {
                return Err(EngineError::Other(format!(
                    "{} does not support compaction",
                    harness.display_name()
                )));
            }
            Compaction::Native => request.prompt = focus.unwrap_or_default(),
            Compaction::SlashText(command) => {
                request.prompt = match &focus {
                    Some(focus) => format!("{command} {focus}"),
                    None => command.clone(),
                };
            }
        }
        let warm = lock(&self.inner.runs)
            .get(chat_id)
            .filter(|h| {
                h.steerable
                    && h.runtime_config.runs_on(harness_id, instance_id.as_deref())
                    && h.started.load(std::sync::atomic::Ordering::Acquire)
                    && !h.retiring.load(std::sync::atomic::Ordering::Acquire)
            })
            .map(|h| (h.turn.clone(), h.compaction.clone()));
        if matches!(compaction, Compaction::SlashText(_))
            && harness.compacts_in_place()
            && let Some((turn, queued)) = warm
        {
            let (done, finished) = oneshot::channel();
            *lock(&queued) = Some(QueuedCompaction {
                note: note.clone(),
                started: false,
                compacted: None,
                done,
            });
            turn.compact(request.prompt);
            return match tokio::time::timeout(COMPACT_TIMEOUT, finished).await {
                Ok(Ok(drain)) => self.compaction_outcome(chat_id, drain),
                Ok(Err(_)) => Err(EngineError::Other(COMPACTION_INTERRUPTED.into())),
                Err(_elapsed) => {
                    lock(&queued).take();
                    Err(EngineError::Other("Context compaction timed out.".into()))
                }
            };
        }
        if self.restart_ends_work(chat_id, harness.compacts_in_place()) {
            return Err(EngineError::Other(BACKGROUND_WORK_REFUSAL.into()));
        }
        // The same engine-owned resume the normal dispatch path injects: a
        // compaction that started a fresh session would compact nothing.
        request.resume = self.inner.resume_for(chat_id, &request.cwd, harness_id);
        if request.resume.is_none() {
            return Ok(CompactOutcome {
                compacted: false,
                pre_tokens: None,
                post_tokens: None,
                message: Some("Nothing to compact".into()),
            });
        }
        self.inner.inject_branch(chat_id, &mut request);

        // Retire a parked warm child so the compaction owns the run slot; a
        // turn actually in flight was refused above.
        self.interrupt(chat_id).await?;

        let handle = self.doc_handle(chat_id)?;
        let run_cwd = request.cwd.clone();
        let RunSetup {
            handle: run,
            controls,
            engine_rx: _engine_rx,
            mut cancel_rx,
        } = RunSetup::new(
            harness_id,
            instance_id,
            harness.clone(),
            &request,
            RunMode::Compaction,
            None,
        );
        let interrupt_token = run.interrupt_token.clone();
        let _cancel_on_drop = interrupt_token.clone().drop_guard();
        {
            let mut runs = lock(&self.inner.runs);
            if runs.contains_key(chat_id) {
                return Err(EngineError::Other("Chat is busy".into()));
            }
            reservation.run_id = Some(run.run_id.clone());
            runs.insert(chat_id.to_string(), run);
        }
        self.inner.set_working_compacting(chat_id);

        let started = match &compaction {
            Compaction::Native => harness.compact(request, controls).await,
            _ => harness.run(request, controls).await,
        };
        match started {
            Err(err) => Err(EngineError::Harness(err)),
            Ok(stream) => {
                match tokio::time::timeout(
                    COMPACT_TIMEOUT,
                    drain_compaction(
                        &self.inner,
                        chat_id,
                        harness_id,
                        &run_cwd,
                        stream,
                        &mut cancel_rx,
                    ),
                )
                .await
                {
                    Err(_elapsed) => {
                        interrupt_token.cancel();
                        lock(&self.inner.compaction_timed_out).insert(chat_id.to_string());
                        Err(EngineError::Other("Context compaction timed out.".into()))
                    }
                    Ok(drain) => self.settle_compaction(&handle, &harness, drain, &note),
                }
            }
        }
    }

    /// Write the compaction's doc effects: one system entry, then the meter
    /// reset to the harness's post-compaction occupancy.
    fn settle_compaction(
        &self,
        handle: &ChatDocHandle,
        harness: &Arc<dyn Harness>,
        drain: CompactionDrain,
        note: &CompactionNote,
    ) -> Result<CompactOutcome, EngineError> {
        if let Some((pre_tokens, post_tokens)) = drain.compacted {
            let written = record_compaction(
                handle.doc(),
                &self.inner.device_id,
                note,
                pre_tokens,
                post_tokens,
            )?;
            attach_compaction_summary(&self.inner, harness, handle.chat_id(), written);
            self.inner
                .owe_compacted_note(handle.chat_id(), harness.id(), note.focus.as_deref());
        }
        self.compaction_outcome(handle.chat_id(), drain)
    }

    fn compaction_outcome(
        &self,
        chat_id: &str,
        drain: CompactionDrain,
    ) -> Result<CompactOutcome, EngineError> {
        let Some((pre_tokens, post_tokens)) = drain.compacted else {
            if let Some(failure) = drain.failure {
                return Err(EngineError::Other(failure));
            }
            return Ok(CompactOutcome {
                compacted: false,
                pre_tokens: None,
                post_tokens: None,
                message: Some(
                    drain
                        .result
                        .map(|result| result.trim().to_string())
                        .filter(|result| !result.is_empty())
                        .unwrap_or_else(|| "Nothing to compact".into()),
                ),
            });
        };
        if self
            .inner
            .edit_agent_compacts(|compacts| compacts.remove(chat_id))
            .is_some()
        {
            self.inner.set_compact_plan(chat_id, None);
        }
        Ok(CompactOutcome {
            compacted: true,
            pre_tokens,
            post_tokens,
            message: None,
        })
    }

    /// The run configuration a compaction inherits: the chat's last dispatched
    /// request, else its durable row (the engine may have restarted since the
    /// last turn). Prompt and resume are the caller's to fill in.
    /// Fork `source_chat_id` after the assistant entry `entry_id` into the
    /// client-minted `new_chat_id`: a new row, a doc holding the source's
    /// entries through that reply, the source's harness session remembered
    /// on the fork, and a pending branch cutting it after the reply. The
    /// source is not written.
    pub fn fork_chat(
        &self,
        source_chat_id: &str,
        entry_id: &str,
        new_chat_id: &str,
    ) -> Result<Chat, EngineError> {
        let (host, ws) = self.branch_context()?;
        let harness = self.branching_harness(&host, source_chat_id)?;
        let entries = self.doc_handle(source_chat_id)?.doc().read_entries()?;
        let ix = entries
            .iter()
            .position(|e| e.id == entry_id && e.role == MessageRole::Assistant)
            .ok_or_else(|| EngineError::Other("That reply is no longer in the chat.".into()))?;
        if entries[ix].status == Some(MessageStatus::Streaming) {
            return Err(EngineError::Other("Wait for the reply to finish.".into()));
        }
        let end = entries[ix + 1..]
            .iter()
            .position(|e| e.role == MessageRole::User)
            .map(|rel| ix + 1 + rel)
            .unwrap_or(entries.len());
        let session = self.inner.stored_harness_session(source_chat_id);
        let anchors = self.inner.anchors(source_chat_id);
        if anchors.dead.contains(entry_id) {
            return Err(EngineError::Other(
                "That reply came from a previous provider: fork from a reply after the switch."
                    .into(),
            ));
        }
        let branch = match &session {
            None => None,
            Some(_) => Some(SessionBranch {
                keep: Some(anchors.live.get(entry_id).cloned().ok_or_else(|| {
                    EngineError::Other(format!(
                        "No checkpoint for this reply: it was recorded before {} checkpoints were tracked.",
                        harness.display_name()
                    ))
                })?),
                drop: entries.get(end).and_then(|e| anchors.live.get(&e.id).cloned()),
            }),
        };
        let chat = ws.create_fork_chat(source_chat_id, new_chat_id)?;
        let handle = self.doc_handle(new_chat_id)?;
        if handle.doc().read_entries()?.is_empty() {
            for entry in &entries[..end] {
                let mut entry = SessionMessageEntry {
                    fork_import: true,
                    ..entry.clone()
                };
                if let Some((uploads, _)) = self.inner.generated_images.get() {
                    crate::html_render::adopt_pages(uploads, new_chat_id, &mut entry);
                }
                handle.doc().push_message(&entry)?;
            }
        }
        self.inner.note_history(new_chat_id, &entries[..end]);
        if let (Some((session, cwd, owner)), Some(branch)) = (session, branch) {
            self.inner.remember_harness_session(
                new_chat_id,
                &session,
                &cwd,
                owner.unwrap_or_else(|| harness.id()),
            );
            let forked_at = chat
                .created_at
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            self.inner
                .set_pending_branch(new_chat_id, branch, Some(forked_at));
        }
        Ok(chat)
    }

    /// Rewind `chat_id` to before the user entry `entry_id`: the doc loses
    /// that entry and everything after it, the context meter clears, and the
    /// next run branches the harness session after the previous reply. The
    /// removed prompt comes back for the composer. A warm child parked
    /// between turns is retired: the branch rides the next run's resume, and
    /// a live mailbox would take the next prompt on the unbranched session.
    pub async fn rewind_chat(
        &self,
        chat_id: &str,
        entry_id: &str,
    ) -> Result<RewindOutcome, EngineError> {
        let (host, _ws) = self.branch_context()?;
        let harness = self.branching_harness(&host, chat_id)?;
        if let Some(why) = host.moved_away(chat_id) {
            return Err(EngineError::Other(why));
        }
        if self.turn_in_flight(chat_id) {
            return Err(EngineError::Other(
                "Stop the running turn before rewinding.".into(),
            ));
        }
        let handle = self.doc_handle(chat_id)?;
        let entries = handle.doc().read_entries()?;
        let ix = entries
            .iter()
            .position(|e| e.id == entry_id && e.role == MessageRole::User)
            .ok_or_else(|| EngineError::Other("That prompt is no longer in the chat.".into()))?;
        let previous_reply = entries[..ix]
            .iter()
            .rev()
            .find(|e| e.role == MessageRole::Assistant);
        let anchors = self.inner.anchors(chat_id);
        // A reply from before a provider switch cannot be branched at; the
        // rewind lands before the switch instead and the next run starts
        // fresh, carrying what is left as text.
        let previous_reply = previous_reply.filter(|reply| !anchors.dead.contains(&reply.id));
        let keep = match previous_reply {
            None => None,
            Some(reply) => Some(anchors.live.get(&reply.id).cloned().ok_or_else(|| {
                EngineError::Other(format!(
                    "No checkpoint before this prompt: it was recorded before {} checkpoints were tracked.",
                    harness.display_name()
                ))
            })?),
        };
        // Before the branch is recorded: the retiring run's Done may still
        // remember a session id, which clears any pending branch.
        self.interrupt(chat_id).await?;
        if lock(&self.inner.runs).contains_key(chat_id) {
            return Err(EngineError::Other(
                "Stop the running turn before rewinding.".into(),
            ));
        }
        let prompt = entry_text(&entries[ix]);
        let removed = handle.doc().truncate_from(entry_id)?;
        let _ = handle.doc().clear_context_usage();
        self.inner.note_history(chat_id, &entries[..ix]);
        match keep {
            Some(keep) => self.inner.set_pending_branch(
                chat_id,
                SessionBranch {
                    keep: Some(keep),
                    drop: anchors.live.get(entry_id).cloned(),
                },
                None,
            ),
            None => {
                let cwd = self
                    .inner
                    .stored_harness_session(chat_id)
                    .map(|(_, cwd, _)| cwd)
                    .unwrap_or_else(|| self.chat_cwd(chat_id));
                self.inner.tombstone_harness_session(chat_id, &cwd)
            }
        }
        Ok(RewindOutcome { prompt, removed })
    }

    /// The chat is moving to another harness: retire whatever child is
    /// parked or running (its Done would re-remember the old session id)
    /// and tombstone the session, so the next run starts fresh and hands
    /// the conversation over as text. The row config is the caller's write.
    pub async fn switch_harness(&self, chat_id: &str) -> Result<(), EngineError> {
        self.interrupt(chat_id).await?;
        let cwd = self
            .inner
            .stored_harness_session(chat_id)
            .map(|(_, cwd, _)| cwd)
            .unwrap_or_else(|| self.chat_cwd(chat_id));
        self.inner.tombstone_harness_session(chat_id, &cwd);
        Ok(())
    }

    /// The conversation so far as the packet the next harness receives —
    /// `None` when there is nothing to hand over. Written onto the switch's
    /// divider entry; [`Inner::harness_prompt`] sends that recorded text as
    /// long as no message followed the divider.
    pub fn provider_switch_packet(&self, chat_id: &str) -> Option<String> {
        let entries = self
            .inner
            .doc_host()?
            .open(chat_id)
            .ok()?
            .doc()
            .read_entries()
            .ok()?;
        let history = bounded_source_copy(&entries, SIDECHAT_CONTEXT_BUDGET_CHARS);
        (!history.is_empty()).then(|| provider_switch_context(&history))
    }

    pub fn reads_threads(&self, config: Option<&zeron_proto::ChatConfig>) -> bool {
        !self.inner.tool_disabled(config, "read_thread")
    }

    pub fn handoff_pointer(
        &self,
        source: &zeron_proto::Chat,
        title: &str,
        config: Option<&zeron_proto::ChatConfig>,
    ) -> Option<String> {
        if self.inner.ipc_port.load(std::sync::atomic::Ordering::Relaxed) == 0
            || !self.reads_threads(config)
        {
            return None;
        }
        let mut packet = format!(
            "Handed off from chat \"{title}\" (id {}). Read it with the zeron read_thread tool before acting.",
            source.id
        );
        if let Some(files) = source
            .cwd
            .as_deref()
            .filter(|cwd| !zeron_proto::projectless::is_home_cwd(cwd))
            .and_then(|cwd| crate::repos::resolve_chat_cwd(cwd, &self.inner.scratch_root()).ok())
        {
            packet.push_str(&format!(" Its files are in {files}."));
        }
        Some(packet)
    }

    fn branch_context(
        &self,
    ) -> Result<(DocHost, crate::workspace_host::WorkspaceHost), EngineError> {
        let host = self
            .inner
            .doc_host()
            .ok_or_else(|| EngineError::Other("doc host not wired into sessions engine".into()))?;
        let ws = self
            .inner
            .workspace()
            .ok_or_else(|| EngineError::Other("workspace not wired into sessions engine".into()))?;
        Ok((host, ws))
    }

    fn chat_cwd(&self, chat_id: &str) -> String {
        self.inner
            .workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .and_then(|chat| chat.cwd)
            .map(|cwd| crate::repos::expand_home(&cwd).unwrap_or(cwd))
            .unwrap_or_else(|| crate::repos::expand_home("~").unwrap_or_else(|_| "~".into()))
    }

    fn branching_harness(
        &self,
        host: &DocHost,
        chat_id: &str,
    ) -> Result<Arc<dyn Harness>, EngineError> {
        let (harness, _) = self
            .inner
            .resolve_for_chat(chat_id, host.harness_for(chat_id))?;
        if !harness.branching() {
            return Err(EngineError::Other(format!(
                "{} cannot fork or rewind a session.",
                harness.display_name()
            )));
        }
        Ok(harness)
    }

    fn compaction_request(&self, chat_id: &str) -> Result<(HarnessId, RunRequest), EngineError> {
        let host = self
            .inner
            .doc_host()
            .ok_or_else(|| EngineError::Other("doc host not wired into sessions engine".into()))?;
        let mut request = match self.last_request(chat_id) {
            Some(request) => request,
            None => {
                let workspace = self.inner.workspace();
                let config = workspace
                    .as_ref()
                    .and_then(|ws| ws.chat_config(chat_id))
                    .ok_or_else(|| {
                        EngineError::Other("This chat has no run configuration yet.".into())
                    })?;
                let cwd = workspace
                    .as_ref()
                    .and_then(|ws| ws.chat(chat_id).ok().flatten())
                    .and_then(|chat| chat.cwd)
                    .unwrap_or_else(|| "~".into());
                RunRequest {
                    code_mode: false,
                    zeron_mcp_only: false,
                    prompt: String::new(),
                    harness: Some(config.harness),
                    model: config.model,
                    reasoning: config.reasoning,
                    model_options: config.model_options,
                    cwd: crate::repos::expand_home(&cwd)
                        .map_err(|error| EngineError::Other(error.to_string()))?,
                    sandbox: config.sandbox,
                    auto_approve: false,
                    access: config.access,
                    plan: config.plan,
                    resume: None,
                    attachments: Vec::new(),
                    worktree: None,
                    mcp: None,
                    branch: None,
                    forked_at: None,
                    computer_control: false,
                    disabled_tools: config.disabled_tools,
                    env: Default::default(),
                    extra_mcp: Vec::new(),
                    system_instructions: None,
                    disable_native_subagents: false,
                }
            }
        };
        let harness_id = host.harness_for_request(chat_id, &request);
        self.inner
            .apply_native_policy(chat_id, harness_id, &mut request.disabled_tools);
        request.attachments.clear();
        // The checkout the chat runs in already exists; cwd points at it.
        request.worktree = None;
        request.branch = None;
        Ok((harness_id, request))
    }

    /// Whether the chat has a run on this device (one `inject_event` can reach).
    pub fn has_run(&self, chat_id: &str) -> bool {
        lock(&self.inner.runs).contains_key(chat_id)
    }

    /// Boot recovery means to bring this chat's killed turn back, and hasn't got
    /// as far as a run holding the chat. (Not `revivals`: dispatch takes its entry
    /// before the run is in place, and a row sent in that moment overtakes it.)
    pub(crate) fn revival_pending(&self, chat_id: &str) -> bool {
        lock(&self.inner.revivals_starting).contains(chat_id)
    }

    /// Fold an engine-made event (a `show_visual` page, a `show_image` image)
    /// into the chat's live run, after whatever the harness streamed so far.
    /// Returns `false` when the chat has no run on this device.
    pub fn inject_event(&self, chat_id: &str, event: AgentEvent) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.engine_tx.send(event).is_ok())
    }

    /// Resolve a pending `request_input` question set. Empty `answers` close
    /// it unanswered — the harness answers with its own decline. Returns
    /// `false` when no such request is pending (unknown id, or the run
    /// already settled).
    pub fn respond_input(
        &self,
        chat_id: &str,
        request_id: &str,
        answers: Vec<UserInputAnswer>,
    ) -> Result<bool, EngineError> {
        let target = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| (h.pending_inputs.clone(), h.engine_tx.clone()));
        let Some((pending, engine_tx)) = target else {
            return Ok(false);
        };
        let Some(resolver) = ({
            let mut pending = lock(&pending);
            match pending.get(request_id) {
                Some(resolver) if !resolver.secret => pending.remove(request_id),
                _ => None,
            }
        }) else {
            return Ok(false);
        };
        let _ = resolver.tx.send(answers.clone());
        let _ = engine_tx.send(AgentEvent::InputResolved {
            request_id: request_id.to_string(),
            answers: Some(answers),
        });
        Ok(true)
    }

    pub fn raise_run_access(&self, chat_id: &str, access: AccessMode) -> bool {
        let raised = {
            let mut runs = lock(&self.inner.runs);
            let Some(run) = runs.get_mut(chat_id) else {
                return false;
            };
            let launch = &mut run.runtime_config.request.access;
            let relaunch = access > *launch;
            if relaunch {
                *launch = access;
            }
            raise_allowance(run, access, None) || relaunch
        };
        if let Some(last) = lock(&self.inner.last_requests).get_mut(chat_id)
            && access > last.access
        {
            last.access = access;
        }
        raised
    }

    pub fn run_scope_access(
        &self,
        chat_id: &str,
        request_id: &str,
        answers: &[UserInputAnswer],
    ) -> Result<Vec<ApprovalAction>, String> {
        let runs = lock(&self.inner.runs);
        let run = runs.get(chat_id).ok_or(
            "that thread's run isn't live on this device, so its request can only be answered once",
        )?;
        let pending = lock(&run.pending_inputs);
        let input = pending
            .get(request_id)
            .ok_or("that request is no longer waiting")?;
        let actions = zeron_harness::approval::grantable(&input.questions).ok_or(
            "only a command, file change or tool approval can be approved for the run; answer this one once",
        )?;
        if !input
            .questions
            .iter()
            .all(|q| zeron_harness::approval::approved(q, answers))
        {
            return Err(
                "approving for the run answers Yes to every question of the request".into(),
            );
        }
        Ok(actions)
    }

    fn reset_allowance(&self, chat_id: &str, run_id: &str) {
        if let Some(run) = lock(&self.inner.runs)
            .get(chat_id)
            .filter(|run| run.run_id == run_id)
        {
            *lock(&run.allowance) = run.runtime_config.request.access;
            lock(&run.grants).clear();
        }
    }

    pub fn allow_for_run(&self, chat_id: &str, actions: Vec<ApprovalAction>, answered: &str) {
        if let Some(run) = lock(&self.inner.runs).get(chat_id) {
            grant_for_run(run, actions, answered);
        }
    }

    pub fn awaits_input(&self, chat_id: &str, request_id: &str) -> bool {
        lock(&self.inner.runs).get(chat_id).is_some_and(|run| {
            lock(&run.pending_inputs)
                .get(request_id)
                .is_some_and(|resolver| !resolver.tx.is_closed())
        })
    }

    pub fn raise_input(
        &self,
        chat_id: &str,
        request_id: &str,
        questions: Vec<UserInputQuestion>,
    ) -> Result<oneshot::Receiver<Vec<UserInputAnswer>>, String> {
        let runs = lock(&self.inner.runs);
        let run = runs
            .get(chat_id)
            .ok_or_else(|| "This chat has no live run to ask in.".to_owned())?;
        if run.computer.turn().is_none() {
            return Err("The turn that asked has already ended.".into());
        }
        let (tx, rx) = oneshot::channel();
        lock(&run.pending_inputs).insert(
            request_id.to_owned(),
            PendingInput {
                person: asks_person(&questions),
                secret: questions.iter().any(UserInputQuestion::is_secret),
                tx,
                questions: questions.clone(),
            },
        );
        run.engine_tx
            .send(AgentEvent::InputRequested {
                request_id: request_id.to_owned(),
                questions,
            })
            .map_err(|_| "The run is ending.".to_owned())?;
        Ok(rx)
    }

    pub async fn ask_user(
        &self,
        chat_id: &str,
        run_secret: &str,
        questions: Vec<UserInputQuestion>,
        wait: std::time::Duration,
    ) -> Result<Option<Vec<UserInputAnswer>>, String> {
        self.ask_user_as(chat_id, run_secret, new_id(), questions, wait)
            .await
    }

    pub async fn ask_user_as(
        &self,
        chat_id: &str,
        run_secret: &str,
        request_id: String,
        questions: Vec<UserInputQuestion>,
        wait: std::time::Duration,
    ) -> Result<Option<Vec<UserInputAnswer>>, String> {
        self.computer_run(chat_id, run_secret)
            .ok_or_else(|| "This chat has no live run to ask in.".to_owned())?;
        let answers = self.raise_input(chat_id, &request_id, questions)?;
        match tokio::time::timeout(wait, answers).await {
            Ok(answers) => Ok(Some(answers.unwrap_or_default())),
            Err(_) => Ok(self.lapse_input(chat_id, &request_id)),
        }
    }

    fn lapse_input(&self, chat_id: &str, request_id: &str) -> Option<Vec<UserInputAnswer>> {
        let runs = lock(&self.inner.runs);
        let Some(run) = runs.get(chat_id) else {
            return Some(Vec::new());
        };
        let Some(input) = lock(&run.pending_inputs).remove(request_id) else {
            return Some(Vec::new());
        };
        lock(&run.lapsed_inputs).insert(request_id.to_owned(), input.questions);
        None
    }

    pub fn answer_lapsed(
        &self,
        chat_id: &str,
        request_id: &str,
        answers: &[UserInputAnswer],
    ) -> Option<Vec<UserInputQuestion>> {
        let runs = lock(&self.inner.runs);
        let run = runs.get(chat_id)?;
        let questions = lock(&run.lapsed_inputs).remove(request_id)?;
        let _ = run.engine_tx.send(AgentEvent::InputResolved {
            request_id: request_id.to_owned(),
            answers: Some(answers.to_vec()),
        });
        Some(questions)
    }

    pub fn change_request_to_send(
        &self,
        chat_id: &str,
        request_id: &str,
        answers: &[UserInputAnswer],
    ) -> Option<String> {
        let runs = lock(&self.inner.runs);
        let run = runs.get(chat_id)?;
        if zeron_harness::approval::carries_change_request(run.runtime_config.harness_id) {
            return None;
        }
        let pending = lock(&run.pending_inputs);
        pending
            .get(request_id)?
            .questions
            .iter()
            .filter(|q| q.approval)
            .find_map(|q| zeron_harness::approval::change_request(q, answers))
            .map(str::to_owned)
    }

    pub fn settle_input(&self, chat_id: &str, request_id: &str) -> bool {
        let runs = lock(&self.inner.runs);
        let Some(run) = runs.get(chat_id) else {
            return false;
        };
        if lock(&run.pending_inputs).remove(request_id).is_none() {
            return false;
        }
        let _ = run.engine_tx.send(AgentEvent::InputResolved {
            request_id: request_id.to_owned(),
            answers: None,
        });
        true
    }

    pub async fn ask_secret(
        &self,
        chat_id: &str,
        run_secret: &str,
        question: UserInputQuestion,
        wait: std::time::Duration,
    ) -> Result<(String, zeron_proto::view::SecretStatus), String> {
        use zeron_proto::view::{SecretStatus, secret_status};
        self.computer_run(chat_id, run_secret)
            .ok_or_else(|| "This chat has no live run to ask in.".to_owned())?;
        let question_id = question.id.clone();
        let request_id = new_id();
        let answers = self.raise_input(chat_id, &request_id, vec![question])?;
        let status = match tokio::time::timeout(wait, answers).await {
            Ok(Ok(answers)) => secret_status(true, Some(&answers)),
            Ok(Err(_)) => SecretStatus::Cancelled,
            Err(_) => {
                let runs = lock(&self.inner.runs);
                if let Some(run) = runs.get(chat_id)
                    && lock(&run.pending_inputs).remove(&request_id).is_some()
                {
                    let _ = run.engine_tx.send(AgentEvent::InputResolved {
                        request_id: request_id.clone(),
                        answers: Some(vec![UserInputAnswer {
                            question_id,
                            labels: vec![SecretStatus::TIMED_OUT.to_owned()],
                            note: None,
                        }]),
                    });
                }
                SecretStatus::TimedOut
            }
        };
        Ok((request_id, status))
    }

    pub(crate) fn take_secret_input(
        &self,
        chat_id: &str,
        request_id: &str,
    ) -> Result<SecretAnswer, String> {
        let runs = lock(&self.inner.runs);
        let run = runs
            .get(chat_id)
            .ok_or_else(|| "The agent that asked has stopped.".to_owned())?;
        let mut pending = lock(&run.pending_inputs);
        if !pending.get(request_id).is_some_and(|input| input.secret) {
            return Err("This secret request is no longer waiting.".into());
        }
        let input = pending.remove(request_id).expect("checked above");
        Ok(SecretAnswer {
            request_id: request_id.to_owned(),
            input: Some(input),
            pending: run.pending_inputs.clone(),
            events: run.engine_tx.clone(),
        })
    }

    pub fn computer_run(&self, chat_id: &str, secret: &str) -> Option<ComputerRun> {
        let runs = lock(&self.inner.runs);
        let run = runs.get(chat_id).filter(|h| h.computer.accepts(secret))?;
        let turn = run.computer.turn();
        Some(ComputerRun {
            run_id: run.run_id.clone(),
            turn_id: turn.as_ref().map(|turn| turn.id.clone()),
            access: run.runtime_config.request.access,
            run_computer_control: run.runtime_config.request.computer_control,
            turn_computer_control: turn.as_ref().is_some_and(|turn| turn.computer_control),
            turn_desktop_revoked: turn.as_ref().is_some_and(|turn| turn.desktop_revoked),
            turn_stopped_apps: turn.map(|turn| turn.stopped_apps).unwrap_or_default(),
            cwd: run.runtime_config.request.cwd.clone(),
        })
    }

    pub fn revoke_computer_turn(&self, chat_id: &str) -> Option<String> {
        lock(&self.inner.runs)
            .get(chat_id)
            .and_then(|run| run.computer.revoke_turn())
    }

    pub fn stop_computer_app(&self, chat_id: &str, app: ComputerStoppedApp) -> Option<String> {
        lock(&self.inner.runs)
            .get(chat_id)
            .and_then(|run| run.computer.stop_app(app))
    }

    pub fn computer_turn_foreground(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
    ) -> ComputerTurnForeground {
        lock(&self.inner.runs)
            .get(chat_id)
            .and_then(|run| run.computer.turn())
            .filter(|turn| turn_id.is_none_or(|id| id == turn.id))
            .map(|turn| turn.foreground)
            .unwrap_or_default()
    }

    pub fn answer_computer_foreground(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
        app: Option<&str>,
        granted: bool,
    ) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|run| run.computer.answer_foreground(turn_id, app, granted))
    }

    pub fn computer_turn_live(&self, chat_id: &str) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .and_then(|run| run.computer.turn())
            .is_some_and(|turn| turn.computer_control)
    }

    pub fn computer_caller(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
    ) -> Result<Option<AccessMode>, String> {
        if let Some(workspace) = self.inner.workspace() {
            match workspace.chat(chat_id) {
                Ok(Some(chat)) if !chat.archived => {}
                _ => return Ok(None),
            }
        }
        let runs = lock(&self.inner.runs);
        let run = runs
            .get(chat_id)
            .ok_or_else(|| "The turn that made this call has ended.".to_owned())?;
        match run.computer.turn() {
            Some(turn) if turn_id.is_none_or(|id| id == turn.id) => {
                Ok(Some(run.runtime_config.request.access))
            }
            _ => Err("The turn that made this call has ended.".into()),
        }
    }

    pub fn computer_visible_use_entries(
        &self,
        chat_id: &str,
    ) -> Result<Vec<crate::computer::visible_use::VisibleUseEntry>, String> {
        let entries = self
            .doc_handle(chat_id)
            .and_then(|handle| Ok(handle.doc().read_entries()?))
            .map_err(|err| err.to_string())?;
        Ok(crate::computer::visible_use::visible_use_entries(&entries))
    }

    pub fn tool_turned_off(&self, name: &str) -> bool {
        self.inner
            .registry
            .tool_settings()
            .disabled(&[])
            .contains(name)
    }

    pub fn computer_chat_label(&self, chat_id: &str) -> Option<String> {
        self.inner
            .workspace()?
            .chat(chat_id)
            .ok()
            .flatten()
            .and_then(|chat| chat.title)
            .filter(|title| !title.trim().is_empty())
    }

    pub fn goal(&self, chat_id: &str) -> Option<SessionGoal> {
        self.inner.goal_of(chat_id)
    }

    fn apply_goal(&self, chat_id: &str, reading: &GoalReading) {
        if let Some(note) = self.read_goal(chat_id, reading) {
            self.write_system_note(chat_id, &note, None);
        }
    }

    fn read_goal(&self, chat_id: &str, reading: &GoalReading) -> Option<String> {
        const CAPPED: &str = "Claude Code stopped after 9 goal checks without progress.";
        let held = self.inner.goal_of(chat_id);
        let session = self.inner.harness_session_of(chat_id);
        match reading {
            GoalReading::Set { condition } => {
                lock(&self.inner.goal_caps_unheld).remove(chat_id);
                self.inner.update_goal(chat_id, |goal| {
                    *goal = Some(SessionGoal {
                        condition: condition.clone(),
                        turns: 0,
                        last_reason: None,
                        paused: None,
                    });
                });
                self.inner.edit_goal_host(chat_id, |host| {
                    *host = GoalHost {
                        session,
                        clear_owed: false,
                    }
                });
                None
            }
            GoalReading::Check { feedback } => {
                let reason = feedback
                    .strip_prefix(&format!("[{}]: ", held?.condition))?
                    .trim()
                    .to_owned();
                self.inner.update_goal(chat_id, |goal| {
                    if let Some(goal) = goal {
                        goal.turns += 1;
                        goal.last_reason = Some(reason);
                    }
                });
                None
            }
            GoalReading::Cap => {
                if held.is_none() {
                    lock(&self.inner.goal_caps_unheld).insert(chat_id.to_owned());
                    return None;
                }
                self.inner.update_goal(chat_id, |goal| {
                    if let Some(goal) = goal {
                        goal.paused = Some(GoalPause::Cap);
                    }
                });
                Some(CAPPED.to_owned())
            }
            GoalReading::Status {
                active: true,
                condition,
                turns,
                last_reason,
            } => {
                let capped = lock(&self.inner.goal_caps_unheld).remove(chat_id);
                if self.inner.goal_clear_owed(chat_id) {
                    self.ask_goal_clear(chat_id);
                    return None;
                }
                let same = held.as_ref().is_some_and(|held| {
                    let kept = held.condition.trim();
                    condition.as_deref().map(str::trim).is_none_or(|read| {
                        read == kept
                            || turns.is_none()
                                && read.strip_prefix(kept).is_some_and(|rest| rest.starts_with(" ("))
                    })
                });
                if same {
                    self.inner.update_goal(chat_id, |goal| {
                        if let Some(goal) = goal {
                            goal.turns = goal.turns.max(turns.unwrap_or(goal.turns));
                            goal.last_reason = last_reason.clone().or(goal.last_reason.take());
                        }
                    });
                    self.inner.edit_goal_host(chat_id, |host| host.session = session);
                    return None;
                }
                let condition = condition.clone()?;
                self.inner.update_goal(chat_id, |goal| {
                    *goal = Some(SessionGoal {
                        condition,
                        turns: turns.unwrap_or(0),
                        last_reason: last_reason.clone(),
                        paused: capped.then_some(GoalPause::Cap),
                    });
                });
                self.inner.edit_goal_host(chat_id, |host| host.session = session);
                capped.then(|| CAPPED.to_owned())
            }
            GoalReading::Status { active: false, .. } | GoalReading::Dropped => {
                lock(&self.inner.goal_caps_unheld).remove(chat_id);
                let held_session = self.inner.goal_session(chat_id);
                self.inner.update_goal(chat_id, |goal| *goal = None);
                self.inner.edit_goal_host(chat_id, |host| *host = GoalHost::default());
                let held = held?;
                if matches!(reading, GoalReading::Dropped)
                    || held_session.is_some() && held_session != session
                {
                    return None;
                }
                let turns = held.turns + 1;
                let unit = if turns == 1 { "turn" } else { "turns" };
                Some(format!("Goal met after {turns} {unit}: {}", held.condition))
            }
            GoalReading::Cleared => {
                self.inner.update_goal(chat_id, |goal| *goal = None);
                self.inner.edit_goal_host(chat_id, |host| *host = GoalHost::default());
                let held = held?;
                Some(format!("Goal cleared: {}", held.condition))
            }
        }
    }

    fn ask_goal_clear(&self, chat_id: &str) {
        let live = lock(&self.inner.runs).get(chat_id).map(|h| h.turn.clone());
        if let Some(turn) = live {
            turn.clear_goal();
        }
    }

    pub fn drop_goal(&self, chat_id: &str) {
        let held = lock(&self.inner.statuses)
            .get(chat_id)
            .is_some_and(|row| row.goal.is_some());
        if held {
            self.inner.update_goal(chat_id, |goal| *goal = None);
        }
    }

    pub fn finish_goal_clear(&self, chat_id: &str, stopped_turn: bool) -> bool {
        let Some(held) = self.inner.goal_of(chat_id) else {
            return false;
        };
        self.inner.edit_goal_host(chat_id, |host| {
            *host = GoalHost {
                session: None,
                clear_owed: true,
            }
        });
        self.inner.update_goal(chat_id, |goal| *goal = None);
        let condition = held.condition.trim_end();
        let stopped = match (stopped_turn, condition.ends_with(['.', '!', '?'])) {
            (false, _) => "",
            (true, true) => " The running turn was stopped.",
            (true, false) => ". The running turn was stopped.",
        };
        self.write_system_note(chat_id, &format!("Goal cleared: {condition}{stopped}"), None);
        self.ask_goal_clear(chat_id);
        true
    }

    pub fn running_goal_clear(&self, chat_id: &str, prompt: &str) -> bool {
        is_goal_clear(prompt) && self.turn_in_flight(chat_id) && self.goal(chat_id).is_some()
    }

    pub fn write_system_note(&self, chat_id: &str, text: &str, hint: Option<&str>) {
        let written = self
            .doc_handle(chat_id)
            .and_then(|handle| Ok(handle.write_system_note(&new_id(), text, hint, now_ms())?));
        if let Err(err) = written {
            tracing::warn!(chat = %chat_id, error = %err, "system note write failed");
        }
    }

    pub fn record_computer_generation(&self, chat_id: &str, generation: u64) {
        let written = self
            .doc_handle(chat_id)
            .and_then(|handle| Ok(handle.doc().set_computer_generation(generation)?));
        if let Err(err) = written {
            tracing::warn!(chat = %chat_id, error = %err, "computer generation write failed");
        }
    }

    pub fn live_computer_control(&self, chat_id: &str) -> Option<bool> {
        lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.request.computer_control)
    }

    /// Boot recovery has a revival of this chat on its way.
    pub(crate) fn reviving(&self, chat_id: &str) -> bool {
        lock(&self.inner.revivals).contains_key(chat_id)
    }

    /// Boot recovery: pick back up every turn the engine itself cut off — a
    /// journal whose last event is not `Done` (the engine died mid-stream), or
    /// a chat its graceful shutdown marked (see [`Self::shutdown`]; that
    /// journal closed normally). A crashed run's abandoned `streaming` doc
    /// entries are stamped `aborted` with a VISIBLE "Run interrupted by engine
    /// restart" error part and its journal closed with a synthetic
    /// `Done{interrupted}`. Then a fresh turn with revival budget left is
    /// re-dispatched against the remembered harness session (zeron: "not just
    /// eulogized"; `MAX_AUTO_RESUME` = 3 consecutive revivals, fresh =
    /// interrupted < 12h ago), under its original user message id.
    ///
    /// What the revived run sends: when the journal and the transcript both
    /// show the provider already working on the turn, and its session
    /// resumes, a short continuation — re-sending the request made the model
    /// read it twice and redo finished side effects (commits, edits).
    /// Otherwise the original prompt, which never reached it. Never revived:
    /// native commands (`/compact`, `/review` are maintenance, not work to
    /// carry on), a turn parked on an unanswered question, a turn that had
    /// already finished, and one the user had stopped (its run had not
    /// settled yet when the engine died).
    ///
    /// Whatever happens to it, a turn cut off never ends in silence: a reply
    /// that reached disk carries the note, and one that didn't (the kill came
    /// before the doc's debounced save, so the transcript ends at the user's
    /// message) gets an entry of its own, as does a revival that fails to start.
    pub fn recover_stale(&self) -> Result<usize, EngineError> {
        const MAX_AUTO_RESUME: u32 = 3;
        const RESUME_FRESH_MS: i64 = 12 * 60 * 60 * 1000;

        // chat → `Some(shutdown time)` for a shutdown's mark, `None` for a
        // crash. A stale journal wins: the engine died before its shutdown
        // closed the turn. A mark counts only over the turn it was made for:
        // a journal whose last turn ended some other way (an older engine
        // marked up front, and that turn went on to finish) has nothing to
        // pick back up.
        let mut cut_off: std::collections::BTreeMap<String, Option<i64>> = self
            .inner
            .journal
            .stale_sessions()?
            .into_iter()
            .map(|chat_id| (chat_id, None))
            .collect();
        for (chat_id, at) in self.inner.journal.shutdown_interrupts()? {
            if cut_off.contains_key(&chat_id) || self.inner.ended_by_shutdown(&chat_id) {
                cut_off.entry(chat_id).or_insert(Some(at));
            } else {
                tracing::info!(chat = %chat_id, "shutdown mark over a turn that ended otherwise: ignored");
                self.inner.journal.clear_shutdown_interrupt(&chat_id);
            }
        }
        let mut recovered = 0usize;
        for (chat_id, shutdown_at) in cut_off {
            self.inner.journal.clear_shutdown_interrupt(&chat_id);
            if lock(&self.inner.runs).contains_key(&chat_id) {
                continue; // a live run owns this journal
            }
            let crashed = shutdown_at.is_none();
            // The user had stopped the turn: the engine died before the
            // stopped run closed its journal.
            let stopped = self.inner.journal.user_stopped(&chat_id);
            self.inner.journal.clear_user_stop(&chat_id);
            let handle = self.doc_handle(&chat_id)?;
            // Harness continuity first: the crashed run's session id may only
            // exist in the journal (the debounced workspace-row write may
            // never have landed) — remember it so the revived run resumes the
            // same harness conversation (zeron recoverDraft, sessions.ts:538).
            if let Some((session_id, cwd, Some(owner))) =
                self.inner.journal_harness_session(&chat_id)
            {
                self.inner
                    .cache_harness_session(&chat_id, &session_id, &cwd, owner);
            }
            let entries = handle.doc().read_entries().unwrap_or_default();
            // The revival prompt: the last user message (idempotent re-dispatch
            // under the SAME id — `write_user_message` dedupes by id, so the
            // transcript never shows a duplicate).
            let prompt = entries
                .iter()
                .rev()
                .find(|e| e.role == MessageRole::User)
                .and_then(|e| {
                    e.parts.iter().find_map(|p| match p {
                        MessagePart::Text { text, .. } => {
                            Some((e.id.clone(), text.clone(), e.from_chat_id.is_none()))
                        }
                        _ => None,
                    })
                });
            let now = now_ms();
            // Fresh: the shutdown was recent; for a crash, the crashed reply's
            // streaming entry is recent — or no reply entry reached disk at
            // all (the doc saves on a debounce, and a kill moments into the
            // turn leaves the user's message as the transcript's last word),
            // and that message is recent.
            let fresh = match shutdown_at {
                Some(at) => now - at < RESUME_FRESH_MS,
                None => entries
                    .iter()
                    .rev()
                    .find(|e| e.status == Some(MessageStatus::Streaming))
                    .or_else(|| entries.last().filter(|e| e.role == MessageRole::User))
                    .is_some_and(|e| now - e.created_at < RESUME_FRESH_MS),
            };
            let tail = self
                .inner
                .journal
                .events_rev(&chat_id)
                .map(|events| turn_tail(events.map_while(Result::ok).map(|(_, e)| e), !crashed))
                .unwrap_or_default();
            let attempts = self
                .inner
                .journal
                .resume_attempts(&chat_id, now - RESUME_FRESH_MS);
            let request = prompt
                .as_ref()
                .and_then(|(_, text, _)| self.revival_request(&chat_id, text));
            if fresh && prompt.is_some() && request.is_none() {
                tracing::warn!(chat = %chat_id, "auto-resume skipped: no run config");
            }
            let continues = self.inner.resume_schedule.get().is_some_and(|schedule| {
                schedule.restart_continuation(&chat_id)
                    == Some(prompt.as_ref().map(|(id, _, _)| id.clone()))
            });
            // A crash's journal can stay open past a finished turn: a parked
            // session's background subagents journal on after its Done. A
            // shutdown only marks a turn it cut off.
            let pickup = match &request {
                Some((_, harness_id))
                    if fresh
                        && !stopped
                        && !continues
                        && !(crashed && tail.finished)
                        && prompt.as_ref().is_some_and(|(_, text, _)| {
                            // `/computer-use` is the engine's own invocation, not the provider's.
                            crate::computer::activation::parse_computer_invocation(text).is_some()
                                || !native_command(text, *harness_id)
                        }) =>
                {
                    if tail.awaiting_input {
                        Pickup::AwaitingAnswer
                    } else if attempts >= MAX_AUTO_RESUME {
                        Pickup::Exhausted
                    } else {
                        Pickup::Resume
                    }
                }
                _ => Pickup::Skip,
            };
            if pickup == Pickup::Resume {
                lock(&self.inner.reviving).insert(chat_id.clone());
            }

            let note = match pickup {
                Pickup::Resume => "Run interrupted by engine restart — resuming".to_owned(),
                Pickup::AwaitingAnswer => "Run interrupted by engine restart while it waited \
                                           for your answer — send a message to continue"
                    .to_owned(),
                Pickup::Exhausted => format!(
                    "Run interrupted by engine restart — not resumed automatically after \
                     {MAX_AUTO_RESUME} tries in a row; send a message to continue"
                ),
                Pickup::Skip => "Run interrupted by engine restart".to_owned(),
            };
            if crashed {
                let done = AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: Some(note.clone()),
                    session_id: None,
                };
                self.inner.publish(&chat_id, &done);
            }
            // A shutdown already finalized its entry (with its own note); a
            // streaming entry here means the snapshot outran that.
            let stamped = handle.mark_abandoned_streams(&note)?.len();
            // Nothing to stamp, not going to run, and not the user's doing or
            // a turn that had finished.
            if stamped == 0 && pickup != Pickup::Resume && !stopped && !(crashed && tail.finished) {
                if let Some(last) = entries.last().filter(|e| e.role == MessageRole::User) {
                    handle.note_turn_failure(&last.id, &note)?;
                }
            }
            if pickup == Pickup::Resume {
                lock(&self.inner.resuming).insert(chat_id.clone());
            }
            self.inner.set_status_with_completion(
                &chat_id,
                SessionStatus::Idle,
                false,
                None,
                false,
                Some(DoneStatus::Interrupted),
            );
            tracing::info!(
                chat = %chat_id,
                stamped,
                crashed,
                ?pickup,
                attempts,
                reached_provider = tail.reached_provider,
                "recovered interrupted session"
            );
            recovered += 1;

            let (
                Pickup::Resume,
                Some((user_id, prompt_text, user_authored)),
                Some((mut request, harness_id)),
            ) = (pickup, prompt, request)
            else {
                continue;
            };
            let attempt =
                self.inner
                    .journal
                    .note_resume_attempt(&chat_id, now, now - RESUME_FRESH_MS);
            // The provider's resumed session already holds this turn when it
            // streamed output for it and the transcript kept that output
            // under this message (an unconfirmed steer below a streaming
            // reply has none of its own). Dispatch drops the continuation
            // again if no session resumes.
            let continuation = (tail.reached_provider && answered_in(&entries, &user_id))
                .then(|| revival_prompt(&prompt_text));
            lock(&self.inner.revivals).insert(
                chat_id.clone(),
                Revival {
                    message_id: user_id.clone(),
                    continuation,
                },
            );
            lock(&self.inner.revivals_starting).insert(chat_id.clone());
            request.resume = None; // dispatch re-injects the remembered session
            request.attachments = Vec::new();
            let sessions = self.clone();
            tokio::spawn(async move {
                async {
                    let Some(host) = sessions.inner.doc_host() else {
                        lock(&sessions.inner.revivals_starting).remove(&chat_id);
                        return;
                    };
                    // A message sent since boot owns the chat now: reviving the
                    // old turn into it would deliver the old request a second
                    // time (dispatch checks again as the run starts).
                    if sessions.has_run(&chat_id) {
                        sessions.inner.drop_revival(&chat_id, &user_id);
                        tracing::info!(chat = %chat_id, "auto-resume skipped: the chat moved on");
                        lock(&sessions.inner.revivals_starting).remove(&chat_id);
                        host.kick_drains();
                        return;
                    }
                    request.computer_control = false;
                    if let (Some(computer), Ok(handle)) = (sessions.computer(), host.open(&chat_id)) {
                        request.computer_control = computer.resolve_computer_control(
                            &chat_id,
                            handle.doc().computer_generation(),
                            &prompt_text,
                            user_authored,
                            dispatched_generation(handle.doc(), &user_id),
                        );
                    }
                    match host
                        .dispatch_with_source_context(
                            &sessions,
                            &chat_id,
                            harness_id,
                            request,
                            Some(user_id.clone()),
                        )
                        .await
                    {
                        // Empty: dispatch found the chat had moved on.
                        Ok(run_id) if run_id.is_empty() => {}
                        Ok(_) => {
                            tracing::info!(chat = %chat_id, attempt, "auto-resumed interrupted run")
                        }
                        Err(err) => {
                            sessions.inner.drop_revival(&chat_id, &user_id);
                            tracing::warn!(chat = %chat_id, error = %err, "auto-resume dispatch failed");
                            let note = format!(
                                "Run interrupted by engine restart, and couldn't be resumed ({err}). \
                                 Send a message to continue."
                            );
                            if let Err(err) = handle.note_turn_failure(&user_id, &note) {
                                tracing::warn!(chat = %chat_id, error = %err, "noting a failed resume failed");
                            }
                            if lock(&sessions.inner.resuming).remove(&chat_id) {
                                sessions.inner.set_status_with_completion(
                                    &chat_id,
                                    SessionStatus::Idle,
                                    false,
                                    None,
                                    false,
                                    Some(DoneStatus::Interrupted),
                                );
                            }
                        }
                    }
                    // Whatever waited behind this revival: a turn it started holds it
                    // again until it ends, and one that didn't start doesn't.
                    lock(&sessions.inner.revivals_starting).remove(&chat_id);
                    host.kick_drains();
                }
                .await;
                lock(&sessions.inner.reviving).remove(&chat_id);
                sessions.inner.sessions_tx.send_modify(|_| {});
            });
        }
        Ok(recovered)
    }

    pub(crate) fn is_reviving(&self, chat_id: &str) -> bool {
        lock(&self.inner.reviving).contains(chat_id)
    }

    /// The run configuration a revived turn dispatches with, and its harness.
    fn revival_request(&self, chat_id: &str, prompt: &str) -> Option<(RunRequest, HarnessId)> {
        let host = self.inner.doc_host()?;
        let mut request = self
            .last_request(chat_id)
            .or_else(|| host.request_from_chat_row(chat_id, prompt))
            // Last resort: the journal's own cwd (zeron's draft config)
            // — a crash can predate the debounced workspace-row write.
            .or_else(|| {
                let (_, cwd, _) = self.inner.journal_harness_session(chat_id)?;
                Some(RunRequest {
                    mcp: None,
                    prompt: String::new(),
                    harness: None,
                    model: None,
                    reasoning: None,
                    model_options: Default::default(),
                    cwd,
                    sandbox: zeron_proto::SandboxLevel::WorkspaceWrite,
                    auto_approve: false,
                    access: zeron_proto::AccessMode::FullAccess,
                    plan: false,
                    code_mode: false,
                    zeron_mcp_only: false,
                    attachments: Vec::new(),
                    resume: None,
                    worktree: None,
                    branch: None,
                    forked_at: None,
                    computer_control: false,
                    disabled_tools: Vec::new(),
                    env: Default::default(),
                    extra_mcp: Vec::new(),
                    system_instructions: None,
                    disable_native_subagents: false,
                })
            })?;
        request.prompt = prompt.to_owned();
        let harness_id = host.harness_for_request(chat_id, &request);
        Some((request, harness_id))
    }

    /// Graceful shutdown: interrupt every live run so streaming entries settle.
    /// A turn still working is flagged first; the ones the shutdown then
    /// actually cuts off are marked as they end, so the next boot picks them
    /// back up like a crashed one ([`Self::recover_stale`]). Runs are stopped
    /// one at a time, and a turn that finishes on its own meanwhile is not
    /// marked. Not flagged: a runtime the user is already stopping (a Stop is
    /// never undone), a turn parked on a question, a session parked between
    /// turns.
    pub async fn shutdown(&self) {
        self.inner
            .shutting_down
            .store(true, std::sync::atomic::Ordering::Release);
        self.warm_stop_all().await;
        self.inner.voice.retire();
        if self
            .inner
            .revive_after_shutdown
            .load(std::sync::atomic::Ordering::Acquire)
        {
            let working: Vec<String> = lock(&self.inner.statuses)
                .values()
                .filter(|session| session.status == SessionStatus::Working)
                .map(|session| session.chat_id.clone())
                .collect();
            let runs = lock(&self.inner.runs);
            for chat_id in working {
                if let Some(run) = runs
                    .get(&chat_id)
                    .filter(|h| !h.retiring.load(std::sync::atomic::Ordering::Acquire))
                {
                    run.shutdown_cut
                        .store(true, std::sync::atomic::Ordering::Release);
                }
            }
        } else {
            // A sign-out stops every turn, like the user's Stop. Each is
            // marked before any is terminated: an engine killed partway
            // through the loop below must not leave the chats it never
            // reached reading as crashed (and revived at the next sign-in).
            let live: Vec<String> = lock(&self.inner.runs).keys().cloned().collect();
            for chat_id in live {
                if self.turn_in_flight(&chat_id) {
                    self.inner.journal.note_user_stop(&chat_id);
                }
            }
        }
        let chats: Vec<String> = lock(&self.inner.runs).keys().cloned().collect();
        for chat_id in chats {
            if let Err(err) = self.terminate(&chat_id).await {
                tracing::warn!(chat = %chat_id, error = %err, "shutdown interrupt failed");
            }
        }
        // Lines still waiting to be written (`run_journal`'s batching).
        self.inner.journal.flush_all();
    }

    /// The engine is going down because its account signed out: the turns
    /// the coming [`Self::shutdown`] cuts off stay ended, rather than
    /// starting again when the account next signs in. Sign-out is the user
    /// ending the session, like a Stop.
    pub fn forgo_revival(&self) {
        self.inner
            .revive_after_shutdown
            .store(false, std::sync::atomic::Ordering::Release);
    }

    fn is_live(&self, chat_id: &str, run_id: &str) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.run_id == run_id)
    }

    fn set_status(&self, chat_id: &str, status: SessionStatus, fresh_start: bool) {
        self.inner.set_status(chat_id, status, fresh_start);
    }

    #[cfg(test)]
    pub(crate) fn set_status_for_test(&self, chat_id: &str, status: SessionStatus) {
        self.set_status(chat_id, status, false);
    }
}

/// What a rewind hands back: the removed prompt, for the composer.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindOutcome {
    pub prompt: String,
    pub removed: usize,
}

/// An entry's prose, text parts only.
pub(crate) fn entry_text(entry: &SessionMessageEntry) -> String {
    entry
        .parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

const COMPUTER_USE_EMPTY_TASK: &str = "Use Zeron Computer for this task.";

/// Ported verbatim from astra `sidechatProviderInput.ts:3-4`.
const SIDECHAT_BOUNDARY_INSTRUCTION: &str = "You are in a sidechat. Treat all prior conversation as reference-only context. Do not continue any prior task automatically. Do not mutate files, git, or the workspace and do not run workspace-changing commands unless the latest user message explicitly asks you to do so after this boundary. Use this sidechat for focused explanation, safety checks, summaries, and alternatives.";

/// How much of the source transcript a sidechat's first turn carries.
const SIDECHAT_CONTEXT_BUDGET_CHARS: usize = 48_000;

fn sidechat_prompt(typed: &str, source_copy: &str) -> String {
    let mut prompt =
        format!("<sidechat_boundary>\n{SIDECHAT_BOUNDARY_INSTRUCTION}\n</sidechat_boundary>\n\n");
    if !source_copy.is_empty() {
        prompt.push_str(&format!(
            "<sidechat_context>\n{source_copy}\n</sidechat_context>\n\n"
        ));
    }
    prompt.push_str(&format!(
        "<latest_user_message>\n{typed}\n</latest_user_message>"
    ));
    prompt
}

/// The source chat's prose — user and assistant text only — walked newest-first
/// until `budget` characters are spent, then joined oldest-first. Tool,
/// reasoning and error parts are not conversation, and a streaming entry is
/// half-written; the oldest kept message is truncated from its start so the
/// text nearest the sidechat's question always survives. A handoff divider's
/// packet already holds everything before it, so the walk ends on it.
fn bounded_source_copy(entries: &[SessionMessageEntry], budget: usize) -> String {
    let mut selected: Vec<String> = Vec::new();
    let mut remaining = budget;
    for entry in entries.iter().rev() {
        if remaining == 0 {
            break;
        }
        if entry.status == Some(MessageStatus::Streaming) {
            continue;
        }
        let (text, earlier) = match entry.role {
            MessageRole::User | MessageRole::Assistant => {
                let text = text_parts(entry);
                if text.is_empty() {
                    continue;
                }
                let role = match entry.role {
                    MessageRole::User => "User",
                    _ => "Assistant",
                };
                (format!("{role}: {text}"), false)
            }
            MessageRole::System => match handoff_packet(entry) {
                Some(packet) => (packet_conversation(packet).to_string(), true),
                None => continue,
            },
        };
        if !text.is_empty() {
            let separator = if selected.is_empty() { 0 } else { 2 };
            let retained = tail(&text, remaining);
            remaining = remaining.saturating_sub(retained.chars().count() + separator);
            selected.push(retained);
        }
        if earlier {
            break;
        }
    }
    selected.reverse();
    selected.join("\n\n")
}

fn tail(text: &str, chars: usize) -> String {
    let skip = text.chars().count().saturating_sub(chars);
    text.chars().skip(skip).collect()
}

fn text_parts(entry: &SessionMessageEntry) -> String {
    entry
        .parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn handoff_packet(entry: &SessionMessageEntry) -> Option<&str> {
    entry.parts.iter().find_map(|part| match part {
        MessagePart::Handoff { text, .. } if entry.role == MessageRole::System => {
            Some(text.as_str())
        }
        _ => None,
    })
}

/// Unwrapped, so a later packet never nests the earlier one's wrapper.
fn packet_conversation(packet: &str) -> &str {
    packet
        .split_once("<previous_conversation>\n")
        .and_then(|(_, rest)| rest.strip_suffix("\n</previous_conversation>"))
        .unwrap_or(packet)
        .trim()
}

/// The chat's harness anchors: `live` ones a branch can cut at, `dead` ones
/// recorded for a session that was tombstoned since (a provider switch).
#[derive(Default)]
struct Anchors {
    live: HashMap<String, String>,
    dead: std::collections::HashSet<String>,
}

/// What a harness receives ahead of the typed message on the first turn after
/// a provider switch: the conversation so far as text. Recorded on the user
/// entry verbatim, so the transcript shows exactly what crossed.
fn provider_switch_context(history: &str) -> String {
    format!(
        "<provider_switch>\nThis chat was moved to you from another agent. Its conversation so far is below as plain text; that agent's tool results and file state were not carried over. Continue from where it left off.\n</provider_switch>\n\n<previous_conversation>\n{history}\n</previous_conversation>"
    )
}

/// A seeded chat holds none of its source's conversation, so a re-sent first
/// turn must resend the recorded packet rather than rebuild one.
fn unanswered_packet(history: &[SessionMessageEntry]) -> Option<String> {
    let ix = history
        .iter()
        .rposition(|entry| handoff_packet(entry).is_some())?;
    let answered = history[ix + 1..].iter().any(|entry| {
        entry.role == MessageRole::Assistant
            && entry.status == Some(MessageStatus::Complete)
            && entry.parts.iter().any(
                |part| matches!(part, MessagePart::Text { text, .. } if !text.trim().is_empty()),
            )
    });
    handoff_packet(&history[ix])
        .filter(|text| !answered && !text.is_empty())
        .map(str::to_owned)
}

/// What crosses into the harness in place of the typed text, and the
/// provider-switch packet inside it when this is that first turn.
struct HarnessPrompt {
    prompt: String,
    handoff: Option<String>,
}

/// What a prompt took from the chat's owed state: put back when the prompt never reaches the agent.
#[derive(Default)]
struct Owed {
    note: Option<String>,
    compacted: Option<String>,
    work_tree: Option<String>,
    restart: Option<String>,
    agent_compacted: bool,
}

#[derive(Default)]
struct SidechatContext {
    completed_assistant: Option<usize>,
    answer_version: Option<loro::VersionVector>,
    source: Option<(String, loro::VersionVector, String)>,
}

/// The uploads id of a picture a tool result carried: `tool-<chat>-<bytes>`,
/// each a SHA-256 in hex, the chat's cut to 16 digits. The same bytes in a
/// chat name one file; a chat's pictures all start `tool-<chat>-`.
fn tool_image_id(chat_id: &str, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let chat = format!("{:x}", Sha256::digest(chat_id.as_bytes()));
    format!("tool-{}-{:x}", &chat[..16], Sha256::digest(bytes))
}

impl Inner {
    /// What crosses into the harness in place of the typed text: a sidechat's
    /// wrap, else — on a chat whose session was tombstoned under a
    /// conversation — that conversation as text (the harness that produced it
    /// is gone, and the new one has never seen it). `None` leaves the typed
    /// text as is. `user_entry_id` is the entry this prompt writes; it is not
    /// part of the history.
    fn harness_prompt(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        typed: &str,
        user_entry_id: &str,
        computer: bool,
    ) -> (Option<HarnessPrompt>, Owed) {
        let wrapped = self.wrapped_prompt(chat_id, typed, user_entry_id, computer);
        // A command picked from the list comes as its reference, which reaches the agent as `/name`.
        let command = zeron_proto::invocation::leading_command(typed).is_some()
            || native_command(typed, harness_id);
        let owed = Owed {
            note: self.take_compact_note(chat_id, command),
            compacted: (!command)
                .then(|| lock(&self.compacted_owed).remove(chat_id))
                .flatten(),
            work_tree: (!command)
                .then(|| lock(&self.work_tree_owed).remove(chat_id))
                .flatten(),
            restart: (!command)
                .then(|| lock(&self.restart_owed).remove(chat_id))
                .flatten(),
            agent_compacted: !command && lock(&self.agent_compacted).remove(chat_id),
        };
        let mission = self.mission_brief(chat_id, user_entry_id);
        let Some(nudge) =
            self.context_nudge(chat_id, harness_id, command, &owed, mission.as_deref())
        else {
            return (wrapped, owed);
        };
        let mut wrapped = wrapped.unwrap_or_else(|| HarnessPrompt {
            prompt: typed.to_owned(),
            handoff: None,
        });
        wrapped.prompt = format!("{}\n\n{nudge}", wrapped.prompt);
        (Some(wrapped), owed)
    }

    fn restore_owed(&self, chat_id: &str, owed: Owed) {
        if let Some(note) = owed.note {
            lock(&self.compact_owed)
                .entry(chat_id.to_string())
                .or_insert(note);
        }
        if let Some(note) = owed.compacted {
            lock(&self.compacted_owed)
                .entry(chat_id.to_string())
                .or_insert(note);
        }
        if let Some(note) = owed.work_tree {
            lock(&self.work_tree_owed)
                .entry(chat_id.to_string())
                .or_insert(note);
        }
        if let Some(note) = owed.restart {
            lock(&self.restart_owed)
                .entry(chat_id.to_string())
                .or_insert(note);
        }
        if owed.agent_compacted {
            lock(&self.agent_compacted).insert(chat_id.to_string());
        }
    }

    fn edit_agent_compacts<R>(
        &self,
        edit: impl FnOnce(&mut HashMap<String, AgentCompact>) -> R,
    ) -> R {
        let mut compacts = lock(&self.agent_compacts);
        let result = edit(&mut compacts);
        self.journal.save_agent_compacts(&compacts);
        result
    }

    /// The chat's context, when its agent can act on a reminder.
    fn reminder_reading(&self, chat_id: &str, harness_id: HarnessId) -> Option<ContextReading> {
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        if self.tool_disabled(config.as_ref(), "compact")
            || !self.auto_compacts(chat_id)
            || self
                .resolve_for_chat(chat_id, harness_id)
                .ok()?
                .0
                .compaction()
                == Compaction::None
        {
            return None;
        }
        self.context_reading(chat_id, config.as_ref())
    }

    fn auto_compacts(&self, chat_id: &str) -> bool {
        self.registry.compaction_settings().missions
            || !self
                .workspace()
                .is_some_and(|workspace| workspace.mission_thread(chat_id))
    }

    fn context_reading(
        &self,
        chat_id: &str,
        config: Option<&zeron_proto::ChatConfig>,
    ) -> Option<ContextReading> {
        let handle = self.doc_host()?.open(chat_id).ok()?;
        let usage = handle.doc().context_usage()?;
        let tokens = usage.tokens?;
        Some(ContextReading {
            tokens,
            baseline: handle.doc().context_baseline(),
            window: config
                .and_then(zeron_proto::model_options::chat_budget)
                .or(usage.window),
            stop: zeron_proto::model_options::ask_stop(config, usage.window, tokens),
        })
    }

    fn tool_disabled(&self, config: Option<&zeron_proto::ChatConfig>, tool: &str) -> bool {
        let chat_disabled = config.map_or(&[][..], |c| &c.disabled_tools);
        self.registry
            .tool_settings()
            .chat_tool_off(chat_disabled, tool)
    }

    fn findings_reminder(&self, chat_id: &str) -> Option<String> {
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        if self.tool_disabled(config.as_ref(), "resolve_findings") {
            return None;
        }
        let lines: Vec<String> = self
            .doc_host()?
            .announce_review_findings(chat_id)
            .into_iter()
            .map(|(task_id, ids)| {
                format!(
                    "Review task {task_id} has findings for you to resolve: {}. Fix or decline each, then call resolve_findings with taskId {task_id}: fixed (with the commit when you made one), skipped or no_change (each with a note saying why).",
                    ids.join(", ")
                )
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Slash commands go out untouched: the note would become their arguments.
    fn take_compact_note(&self, chat_id: &str, command: bool) -> Option<String> {
        if command {
            return None;
        }
        self.cancel_agent_compact(chat_id, "a newer message reached you");
        lock(&self.compact_owed).remove(chat_id)
    }

    /// A compaction already running is past cancelling.
    fn cancel_agent_compact(&self, chat_id: &str, why: &str) {
        let pending = lock(&self.agent_compacts).get(chat_id).cloned();
        if let Some(request) = pending
            && !lock(&self.compacting).contains(chat_id)
        {
            self.drop_agent_compact(chat_id, &request, why);
        }
    }

    fn mission_brief(&self, chat_id: &str, user_entry_id: &str) -> Option<String> {
        if lock(&self.mission_turns).get(chat_id).map(String::as_str) != Some(user_entry_id) {
            return None;
        }
        let brief = self.mission(chat_id).map(crate::rpc::mission_brief)?;
        Some(match self.plan_in_flight(chat_id) {
            Some(left) => format!("{brief}\n{left}"),
            None => brief,
        })
    }

    /// The current plan's started step count and the titles of the steps not run yet.
    fn plan_split(&self, chat_id: &str) -> Option<(usize, Vec<String>)> {
        let workspace = self.workspace()?;
        let chat = workspace.chat(chat_id).ok().flatten()?;
        let steps: Vec<_> = workspace
            .steps_of(chat_id)
            .into_iter()
            .filter(|step| chat.in_current_plan(step))
            .collect();
        let (started, left): (Vec<_>, Vec<_>) =
            steps.into_iter().partition(|step| workspace.step_started(step));
        Some((started.len(), left.into_iter().map(|step| step.title).collect()))
    }

    fn plan_in_flight(&self, chat_id: &str) -> Option<String> {
        let (started, left) = self.plan_split(chat_id)?;
        if started == 0 || left.is_empty() {
            return None;
        }
        Some(format!(
            "Your current plan is still running and keeps its steps that have not run yet ({}): write only the steps this message adds, and they join that plan. To drop a step, mark it skipped with the plan tool, action \"step\".",
            left.join("; ")
        ))
    }

    fn driver_reports_background(&self, chat_id: &str) -> bool {
        lock(&self.runs)
            .get(chat_id)
            .is_some_and(|h| h.turn.background_live())
    }

    fn background_work(&self, chat_id: &str) -> (usize, u32) {
        let (tasks, subagents) = lock(&self.statuses).get(chat_id).map_or((0, 0), |s| {
            (
                s.background_tasks.len(),
                s.running_subagents.max(u32::from(s.held_by_subagents)),
            )
        });
        (
            tasks.max(usize::from(self.driver_reports_background(chat_id))),
            subagents,
        )
    }

    fn kept_state(&self, chat_id: &str) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some((_, left)) = self.plan_split(chat_id)
            && !left.is_empty()
        {
            lines.push(format!("- Plan steps not run yet: {}", left.join("; ")));
        }
        if let Some(chat) = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
        {
            let (path, branch, dirty) = match &chat.work_tree {
                Some(tree) => (Some(tree.path.clone()), tree.branch.clone(), tree.dirty_files),
                None => (chat.cwd.clone(), chat.branch.clone(), 0),
            };
            if let Some(path) = path {
                let mut line = format!("- Working in {path}");
                if let Some(branch) = branch {
                    line.push_str(&format!(" on branch {branch}"));
                }
                if dirty > 0 {
                    line.push_str(&format!(", {dirty} files changed and not committed"));
                }
                lines.push(line);
            }
        }
        let (tasks, subagents) = self.background_work(chat_id);
        if tasks + subagents as usize > 0 {
            lines.push(format!(
                "- Still running, and will report back: {tasks} background tasks and {subagents} sub-agents"
            ));
        }
        lines
    }

    /// Claude Code gets these facts before it compacts, through the PreCompact hook.
    fn owe_compacted_note(&self, chat_id: &str, harness_id: HarnessId, focus: Option<&str>) {
        if harness_id == HarnessId::ClaudeCode {
            return;
        }
        let mut lines = Vec::new();
        if let Some(focus) = focus {
            lines.push(format!("- The compaction was asked to keep: {focus}"));
        }
        lines.extend(self.kept_state(chat_id));
        let messages = self.person_messages(chat_id);
        if !messages.is_empty() {
            lines.push(format!(
                "- The person's messages in this chat, oldest first, word for word up to each cut:\n{}",
                messages.join("\n")
            ));
        }
        if lines.is_empty() {
            return;
        }
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        if !self.tool_disabled(config.as_ref(), "read_thread") {
            lines.push(format!(
                "- Earlier turns in full: read_thread with threadId {chat_id}"
            ));
        }
        lock(&self.compacted_owed).insert(
            chat_id.to_string(),
            format!(
                "This chat's context was just compacted, and its summary may have lost details. What Zeron kept from before it:\n{}",
                lines.join("\n")
            ),
        );
    }

    fn person_messages(&self, chat_id: &str) -> Vec<String> {
        let Some(entries) = self
            .doc_host()
            .and_then(|host| host.open(chat_id).ok())
            .and_then(|handle| handle.doc().read_entries().ok())
        else {
            return Vec::new();
        };
        let texts: Vec<String> = entries
            .iter()
            .filter(|entry| entry.role == MessageRole::User && entry.from_chat_id.is_none())
            .map(entry_text)
            .filter(|text| !text.is_empty())
            .collect();
        let mut kept = Vec::new();
        let mut used = 0;
        for (index, text) in texts.iter().enumerate().rev() {
            let max = if index + 1 == texts.len() { 4_000 } else { 500 };
            let line = format!(
                "  - {}",
                clip_chars(&zeron_proto::view::single_line(text), max)
            );
            if used + line.len() > 12_000 {
                break;
            }
            used += line.len();
            kept.push(line);
        }
        let left_out = texts.len() - kept.len();
        kept.reverse();
        if left_out > 0 {
            kept.insert(0, format!("  - ({left_out} earlier messages left out)"));
        }
        kept
    }

    fn last_user_text(&self, chat_id: &str) -> Option<String> {
        let handle = self.doc_host()?.open(chat_id).ok()?;
        let entries = handle.doc().read_entries().ok()?;
        let text = entry_text(
            entries
                .iter()
                .rev()
                .find(|entry| entry.role == MessageRole::User && entry.from_chat_id.is_none())?,
        );
        // The CLI cuts a hook's output at 10,000 characters.
        (!text.is_empty()).then(|| text.chars().take(4_000).collect())
    }

    fn mission(&self, chat_id: &str) -> Option<zeron_proto::ChatMission> {
        let chat = self.workspace()?.chat(chat_id).ok().flatten()?;
        let off = |tool| self.tool_disabled(chat.config.as_ref(), tool);
        chat.mission()
            .filter(|_| !off("plan") && !off("create_chat"))
    }

    fn context_nudge(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        command: bool,
        owed: &Owed,
        mission: Option<&str>,
    ) -> Option<String> {
        if command {
            return None;
        }
        let reminder = if owed.agent_compacted {
            None
        } else {
            let nudge = self.registry.compaction_settings().nudge_tokens;
            let chat = self
                .workspace()
                .and_then(|workspace| workspace.chat(chat_id).ok().flatten());
            let config = chat.as_ref().and_then(|chat| chat.config.as_ref());
            // A delegated child has nobody steering it to hand work to.
            let can_hand_off = chat.as_ref().is_some_and(|chat| chat.delegation.is_none())
                && !self.tool_disabled(config, "create_chat")
                && !self.tool_disabled(config, "create_thread");
            let reading = self.reminder_reading(chat_id, harness_id);
            // The message itself asks, so a stop it arrives past is marked without a reminder.
            if let Some(reading) = &reading {
                self.reach_ask_stop(chat_id, reading);
            }
            reading
                .filter(|reading| reading.past_floor(nudge))
                .map(|_| {
                    if can_hand_off {
                        "This chat is long. Before answering, decide whether this message starts a new task or topic or continues the current one. Continuing, including any follow-up question: do not compact. New task or topic, and the current work is finished: call compact first, with the message as continueWith, and do nothing else this turn; it runs after the turn ends, so name what to keep. New task or topic that does not need this chat, and the current work is unfinished: do not do it here and do not compact. If it can be briefed in full and only its result matters, call create_chat and report the result here. If the person will have to steer it, call create_thread with what it needs to know and say here where it went."
                    } else {
                        "This chat is long. Before answering, decide whether this message starts a new task or topic or continues the current one. New task or topic: call compact first, with the message as continueWith, and do nothing else this turn; it runs after the turn ends, so name what to keep. Continuing, including any follow-up question: do not compact."
                    }
                    .to_string()
                })
        };
        let findings = self.findings_reminder(chat_id);
        let lines: Vec<&str> = [
            owed.compacted.as_deref(),
            owed.note.as_deref(),
            owed.work_tree.as_deref(),
            owed.restart.as_deref(),
            mission,
            findings.as_deref(),
            reminder.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!lines.is_empty()).then(|| {
            format!(
                "<system-reminder>\n{}\n</system-reminder>",
                lines.join("\n")
            )
        })
    }

    fn drop_agent_compact(&self, chat_id: &str, request: &AgentCompact, why: &str) {
        self.edit_agent_compacts(|compacts| compacts.remove(chat_id));
        self.set_compact_plan(chat_id, None);
        let mut note = format!(
            "Your queued compaction was cancelled: {why} before it ran. Call compact again if it still fits."
        );
        if let Some(text) = &request.continue_with {
            note.push_str(&format!(" Its continueWith was: {text}"));
        }
        lock(&self.compact_owed).insert(chat_id.to_string(), note);
    }

    /// At each ask stop of a chat with an ask point, once: a long run of tool calls sees no new
    /// message. Going on past it extends the chat to the next stop, so nothing else is asked of
    /// the agent. No tags: the CLI wraps hook context in its own system reminder and escapes ours.
    fn mid_turn_nudge(&self, chat_id: &str) -> Option<String> {
        let harness_id = self.doc_host()?.harness_for(chat_id);
        let reading = self.reminder_reading(chat_id, harness_id)?;
        self.reach_ask_stop(chat_id, &reading).then(|| {
            "This chat has reached the point where it decides whether to carry its history further. If the step you just finished closes a piece of work and the rest needs only its conclusions, call compact with continueWith naming the remaining steps and end your turn. Otherwise keep going: nothing else is needed.".to_string()
        })
    }

    /// Whether `reading` reached an ask stop not reached before, recording it and when in the chat's
    /// doc. A reading below the last stop means the chat compacted since, which starts the stops over.
    fn reach_ask_stop(&self, chat_id: &str, reading: &ContextReading) -> bool {
        let _held = lock(&self.ask_stops);
        let Some(handle) = self.doc_host().and_then(|host| host.open(chat_id).ok()) else {
            return false;
        };
        let doc = handle.doc();
        let mut last = doc.context_asks().last().map_or(0, |ask| ask.stop);
        if reading.tokens < last {
            let _ = doc.clear_context_asks();
            last = 0;
        }
        match reading.stop {
            Some(stop) if stop > last => {
                let _ = doc.record_context_ask(zeron_proto::ContextAsk { stop, at_ms: crate::now_ms() });
                true
            }
            _ => false,
        }
    }

    fn wrapped_prompt(
        &self,
        chat_id: &str,
        typed: &str,
        user_entry_id: &str,
        computer: bool,
    ) -> Option<HarnessPrompt> {
        let invoked = computer
            .then(|| crate::computer::activation::parse_computer_invocation(typed))
            .flatten()
            .map(|task| {
                if task.is_empty() {
                    COMPUTER_USE_EMPTY_TASK.to_owned()
                } else {
                    task
                }
            });
        let stripped = invoked.clone().map(|prompt| HarnessPrompt {
            prompt,
            handoff: None,
        });
        let typed = invoked.as_deref().unwrap_or(typed);
        if let Some(prompt) = self.sidechat_harness_prompt(chat_id, typed) {
            return Some(HarnessPrompt {
                prompt,
                handoff: None,
            });
        }
        if !self.session_tombstoned(chat_id) {
            return stripped;
        }
        self.provider_switch_prompt(chat_id, typed, user_entry_id)
            .or(stripped)
    }

    fn provider_switch_prompt(
        &self,
        chat_id: &str,
        typed: &str,
        user_entry_id: &str,
    ) -> Option<HarnessPrompt> {
        let entries = self
            .doc_host()?
            .open(chat_id)
            .ok()?
            .doc()
            .read_entries()
            .ok()?;
        let history: Vec<SessionMessageEntry> = entries
            .into_iter()
            .filter(|entry| entry.id != user_entry_id)
            .collect();
        let (context, handoff) = match unanswered_packet(&history) {
            Some(context) => (context, None),
            None => {
                let history = bounded_source_copy(&history, SIDECHAT_CONTEXT_BUDGET_CHARS);
                if history.is_empty() {
                    return None;
                }
                let context = provider_switch_context(&history);
                (context.clone(), Some(context))
            }
        };
        Some(HarnessPrompt {
            prompt: format!("{context}\n\n<latest_user_message>\n{typed}\n</latest_user_message>"),
            handoff,
        })
    }

    /// What a sidechat's harness receives in place of the typed text: the
    /// boundary instruction, the source transcript on the first turn, and the
    /// typed message. `None` for an ordinary chat, which is every chat whose
    /// row names no source.
    fn sidechat_harness_prompt(&self, chat_id: &str, typed: &str) -> Option<String> {
        let source_id = self
            .workspace()?
            .chat(chat_id)
            .ok()
            .flatten()?
            .sidechat_source_chat_id?;
        let host = self.doc_host()?;
        let handle = host.open(chat_id).ok()?;
        let mut contexts = lock(&self.sidechat_contexts);
        let context = contexts.entry(chat_id.to_string()).or_default();
        let version = handle.doc().doc().oplog_vv();
        if context.answer_version.as_ref() != Some(&version) {
            context.completed_assistant = handle
                .doc()
                .completed_assistant_index(context.completed_assistant);
            context.answer_version = Some(version);
        }
        if context.completed_assistant.is_some() {
            context.source = None;
            return Some(sidechat_prompt(typed, ""));
        }
        // An interrupted first turn still carries source context. Refresh the
        // bounded copy only when its source changes; never cache an open error.
        let Ok(source) = host.open(&source_id) else {
            return Some(sidechat_prompt(typed, ""));
        };
        let source_version = source.doc().doc().oplog_vv();
        if context
            .source
            .as_ref()
            .is_none_or(|(id, version, _)| id != &source_id || version != &source_version)
        {
            let copy = source
                .doc()
                .read_entries()
                .ok()
                .map(|entries| bounded_source_copy(&entries, SIDECHAT_CONTEXT_BUDGET_CHARS));
            let Some(copy) = copy else {
                return Some(sidechat_prompt(typed, ""));
            };
            context.source = Some((source_id, source_version, copy));
        }
        Some(sidechat_prompt(typed, &context.source.as_ref()?.2))
    }

    /// Store image bytes a tool result already carried. The model-supplied
    /// path is never opened. A bad payload leaves no preview and does not
    /// fail the turn. Each file is named by its chat (a subagent's results
    /// are its chat's too) and its bytes: the same picture again in a chat is one file,
    /// not a copy per read, and a chat's files can be found by its prefix
    /// when it goes (`tool_image_id`).
    async fn store_tool_result_images(
        &self,
        chat_id: &str,
        tool_id: &str,
        payloads: Vec<zeron_proto::ToolResultImage>,
    ) -> Vec<String> {
        let Some((uploads, _)) = self.generated_images.get() else {
            tracing::warn!(
                chat = %chat_id,
                tool = %tool_id,
                "tool image dropped: uploads are not configured"
            );
            return Vec::new();
        };
        let uploads = uploads.clone();
        let chat_id = chat_id.to_owned();
        let tool_id = tool_id.to_owned();
        let chat_for_log = chat_id.clone();
        let tool_for_log = tool_id.clone();
        tokio::task::spawn_blocking(move || {
            use base64::Engine as _;
            let mut paths = Vec::new();
            for (index, payload) in payloads.into_iter().enumerate().take(4) {
                let bytes = match base64::engine::general_purpose::STANDARD
                    .decode(payload.data_base64.trim())
                {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        tracing::warn!(
                            chat = %chat_id,
                            tool = %tool_id,
                            index,
                            error = %err,
                            "tool image rejected"
                        );
                        continue;
                    }
                };
                let id = tool_image_id(&chat_id, &bytes);
                match uploads.store_shown_image(&id, &payload.name, &bytes) {
                    Ok(image) => paths.push(image.path),
                    Err(err) => {
                        tracing::warn!(
                            chat = %chat_id,
                            tool = %tool_id,
                            index,
                            error = %err,
                            "tool image rejected"
                        );
                    }
                }
            }
            paths
        })
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(
                chat = %chat_for_log,
                tool = %tool_for_log,
                error = %err,
                "tool image store failed"
            );
            Vec::new()
        })
    }

    /// Journal + broadcast one event (the two unconditional legs of the pipeline).
    /// Sanitize before ANY journal/publish path, including nested subagent events.
    async fn prepare_generated_image(
        &self,
        chat_id: &str,
        event: AgentEvent,
        seen: &mut std::collections::HashSet<String>,
    ) -> Vec<AgentEvent> {
        let mut parents = Vec::new();
        let mut leaf = event;
        while let AgentEvent::Subagent {
            parent_tool_use_id,
            event,
        } = leaf
        {
            parents.push(parent_tool_use_id);
            leaf = *event;
        }
        let events = match leaf {
            AgentEvent::GeneratedImage { id, path, .. } => {
                let key = std::iter::once(chat_id)
                    .chain(parents.iter().map(String::as_str))
                    .chain(std::iter::once(id.as_str()))
                    .collect::<Vec<_>>()
                    .join("\0");
                if seen.contains(&key) {
                    return vec![];
                }
                let result = if let Some((uploads, allowed_root)) = self.generated_images.get() {
                    let uploads = uploads.clone();
                    let root = self
                        .instance_codex_home(chat_id)
                        .map(|home| home.join("generated_images"))
                        .unwrap_or_else(|| allowed_root.clone());
                    let stable_key = key.clone();
                    tokio::task::spawn_blocking(move || {
                        uploads.import_generated_image(
                            std::path::Path::new(&path),
                            &root,
                            &stable_key,
                        )
                    })
                    .await
                    .unwrap_or_else(|err| Err(EngineError::Other(err.to_string())))
                } else {
                    Err(EngineError::Other(
                        "Generated image intake is not configured".into(),
                    ))
                };
                match result {
                    Ok(image) => {
                        seen.insert(key);
                        vec![AgentEvent::GeneratedImage {
                            id,
                            path: image.path,
                            name: image.name,
                            mime_type: image.mime_type,
                        }]
                    }
                    Err(err) => {
                        tracing::warn!(chat = %chat_id, error = %err, "generated image import failed");
                        vec![
                            AgentEvent::ToolResult {
                                id: id.strip_suffix(":image").unwrap_or(&id).into(),
                                is_error: true,
                                output: None,
                                diff: None,
                                preview_paths: Vec::new(),
                                image_payloads: Vec::new(),
                                exit_code: None,
                            },
                            AgentEvent::Error {
                                message: "Generated image unavailable".into(),
                            },
                        ]
                    }
                }
            }
            // A tool part's preview paths are only ever the engine's own
            // copies in uploads: clients read them as pictures as they are
            // (zgx reads a local chat's straight from disk), so a path an
            // adapter put there (`/dev/zero`, a file elsewhere) never reaches
            // the doc.
            AgentEvent::ToolResult {
                id,
                is_error,
                output,
                diff,
                preview_paths: _,
                image_payloads,
                exit_code,
            } if !image_payloads.is_empty() => {
                let stored = self
                    .store_tool_result_images(chat_id, &id, image_payloads)
                    .await;
                vec![AgentEvent::ToolResult {
                    id,
                    is_error,
                    output,
                    diff,
                    preview_paths: stored,
                    image_payloads: Vec::new(),
                    exit_code,
                }]
            }
            AgentEvent::ToolResult {
                id,
                is_error,
                output,
                diff,
                preview_paths,
                image_payloads,
                exit_code,
            } if !preview_paths.is_empty() => {
                tracing::warn!(chat = %chat_id, tool = %id, "tool preview paths without stored images dropped");
                vec![AgentEvent::ToolResult {
                    id,
                    is_error,
                    output,
                    diff,
                    preview_paths: Vec::new(),
                    image_payloads,
                    exit_code,
                }]
            }
            other => vec![other],
        };
        events
            .into_iter()
            .map(|mut event| {
                for parent in parents.iter().rev() {
                    event = AgentEvent::Subagent {
                        parent_tool_use_id: parent.clone(),
                        event: Box::new(event),
                    };
                }
                event
            })
            .collect()
    }

    fn meter_tokens(
        &self,
        chat_id: &str,
        now: std::time::Instant,
        f: impl FnOnce(&mut crate::token_rate::TokenRate),
    ) {
        const PUBLISH_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
        let mut rates = lock(&self.token_rates);
        let live = rates
            .entry(chat_id.to_string())
            .or_insert_with(LiveTokenRate::new);
        f(&mut live.meter);
        if live
            .sent_at
            .is_some_and(|at| now.saturating_duration_since(at) < PUBLISH_EVERY)
        {
            return;
        }
        live.sent_at = Some(now);
        let rate = live.meter.rate(now).map(|r| r.round() as u32);
        live.tx
            .send_if_modified(|slot| std::mem::replace(slot, rate) != rate);
    }

    fn publish(&self, chat_id: &str, event: &AgentEvent) -> u64 {
        self.publish_with_execution_key(chat_id, event, None)
    }

    fn publish_with_execution_key(
        &self,
        chat_id: &str,
        event: &AgentEvent,
        execution_key: Option<&str>,
    ) -> u64 {
        let seq = match self
            .journal
            .append_with_execution_key(chat_id, event, execution_key)
        {
            Ok(seq) => seq,
            Err(err) => {
                tracing::error!(chat = %chat_id, error = %err, "journal append failed");
                0
            }
        };
        // The journal now closes the turn a Stop marked (see
        // `SessionsEngine::note_user_stop`).
        if matches!(event, AgentEvent::Done { .. }) {
            self.journal.clear_user_stop(chat_id);
        }
        // A turn's error, for plugins' events: a usage limit hit, a login
        // expired (`plugins::agents`; told only if it's one of those).
        let problem = match event {
            AgentEvent::Error { message } => Some(message.as_str()),
            AgentEvent::Done { error: Some(error), .. } => Some(error.as_str()),
            _ => None,
        };
        if let (Some(message), Some(plugins)) = (problem, self.plugins.get()) {
            plugins.agents().observe_problem(chat_id, message);
        }
        // Its final reply, told with its `turn.finished` (`messages.read`).
        if let (AgentEvent::Done { result: Some(reply), .. }, Some(plugins)) = (event, self.plugins.get()) {
            plugins.agents().observe_reply(chat_id, reply);
        }
        if let Some(hub) = lock(&self.hubs).get(chat_id) {
            let _ = hub.send(JournaledEvent {
                seq,
                event: event.clone(),
            });
        }
        seq
    }

    /// Whether a question of this chat's waits on the person.
    fn awaiting_input(&self, chat_id: &str) -> bool {
        lock(&self.statuses)
            .get(chat_id)
            .is_some_and(|session| session.status == SessionStatus::AwaitingInput)
    }

    /// Whether the chat is open anywhere, and when its last viewer left.
    fn view_state(&self, chat_id: &str) -> (bool, Option<tokio::time::Instant>) {
        let state = self.viewers.state(chat_id);
        (state.count > 0, state.left_at)
    }

    /// Bump the session's freshness on stream activity WITHOUT a status
    /// transition. Long silent-LOOKING stretches (thinking heartbeats, a big
    /// tool input being generated) still carry events — the UI's 45s
    /// staleness gate must not flip "Working" off mid-run. Each touch is a
    /// stored registry write, so it comes only as often as that gate needs
    /// ([`zeron_proto::view::SESSION_HEARTBEAT_MS`]), and never for a row
    /// with nothing to expire: a session parked idle after its turn read the
    /// same with or without one, and touched every 15 s for its 30 minutes.
    fn touch_session(&self, chat_id: &str) {
        let now = Utc::now();
        let session = {
            let mut statuses = lock(&self.statuses);
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            if !touch_due(entry, now) {
                return;
            }
            entry.updated_at = now;
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.touch_session(&session);
        }
    }

    fn set_status(&self, chat_id: &str, status: SessionStatus, fresh_start: bool) {
        self.set_status_with_completion(chat_id, status, fresh_start, None, false, None);
    }

    fn stored_session(&self, chat_id: &str) -> Option<Session> {
        self.workspace()?
            .read_sessions()
            .ok()?
            .into_iter()
            .find(|s| s.chat_id == chat_id && s.device_id == self.device_id)
    }

    fn goal_of(&self, chat_id: &str) -> Option<SessionGoal> {
        if let Some(entry) = lock(&self.statuses).get(chat_id) {
            return entry.goal.clone();
        }
        self.stored_session(chat_id)?.goal
    }

    fn goal_clear_owed(&self, chat_id: &str) -> bool {
        lock(&self.goal_hosts)
            .get(chat_id)
            .is_some_and(|host| host.clear_owed)
    }

    fn goal_session(&self, chat_id: &str) -> Option<String> {
        lock(&self.goal_hosts)
            .get(chat_id)
            .and_then(|host| host.session.clone())
    }

    fn edit_goal_host(&self, chat_id: &str, change: impl FnOnce(&mut GoalHost)) {
        let mut hosts = lock(&self.goal_hosts);
        let before = hosts.get(chat_id).cloned().unwrap_or_default();
        let mut host = before.clone();
        change(&mut host);
        if host == before {
            return;
        }
        if host == GoalHost::default() {
            hosts.remove(chat_id);
        } else {
            hosts.insert(chat_id.to_owned(), host);
        }
        self.journal.save_goal_hosts(&hosts);
    }

    fn harness_session_of(&self, chat_id: &str) -> Option<String> {
        lock(&self.harness_sessions)
            .get(chat_id)
            .map(|known| known.session_id.clone())
            .filter(|id| !id.is_empty())
    }

    fn update_goal(&self, chat_id: &str, change: impl FnOnce(&mut Option<SessionGoal>)) {
        let known = lock(&self.statuses).contains_key(chat_id);
        let stored = (!known).then(|| self.stored_session(chat_id)).flatten();
        let session = {
            let mut statuses = lock(&self.statuses);
            if let Some(old) = stored {
                statuses.entry(chat_id.to_owned()).or_insert(Session {
                    status: SessionStatus::Idle,
                    started_at: None,
                    running_subagents: 0,
                    background_tasks: Vec::new(),
                    terminal_activity: None,
                    waiting: None,
                    blocked_on_wait: false,
                    ..old
                });
            }
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            let before = entry.goal.clone();
            change(&mut entry.goal);
            if entry.goal == before {
                return;
            }
            entry.updated_at = Utc::now();
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
    }

    fn goal_chat_left(&self, chat_id: &str) -> bool {
        self.workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
            .and_then(|chat| chat.config)
            .is_some_and(|config| config.harness != HarnessId::ClaudeCode)
    }

    fn goal_turn_ended(&self, chat_id: &str, status: DoneStatus) {
        lock(&self.goal_caps_unheld).remove(chat_id);
        if self.goal_of(chat_id).is_none() {
            return;
        }
        if self.goal_chat_left(chat_id) {
            self.update_goal(chat_id, |goal| *goal = None);
        } else if status == DoneStatus::Interrupted {
            self.update_goal(chat_id, |goal| {
                if let Some(goal) = goal.as_mut().filter(|goal| goal.paused.is_none()) {
                    goal.paused = Some(GoalPause::Stopped);
                }
            });
        }
    }

    /// Publish how many subagents of `chat_id` are streaming. A change is
    /// mirrored like any status transition (it doubles as a heartbeat); an
    /// unchanged count is a no-op, and a chat without a status row has
    /// nothing to badge yet.
    fn set_running_subagents(&self, chat_id: &str, running: usize, models: Vec<String>) {
        let running = u32::try_from(running).unwrap_or(u32::MAX);
        let session = {
            let mut statuses = lock(&self.statuses);
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            if entry.running_subagents == running && entry.running_subagent_models == models {
                return;
            }
            entry.running_subagents = running;
            entry.running_subagent_models = models;
            entry.updated_at = Utc::now();
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
    }

    fn awaits_person(&self, chat_id: &str, run_id: &str, except: Option<&str>) -> bool {
        lock(&self.runs)
            .get(chat_id)
            .filter(|h| h.run_id == run_id)
            .is_some_and(|h| {
                // A closed resolver means the harness stopped waiting: the agent withdrew it.
                lock(&h.pending_inputs).iter().any(|(id, input)| {
                    input.person && !input.tx.is_closed() && except != Some(id.as_str())
                })
            })
    }

    /// Publish the background processes `chat_id`'s runtime runs, mirrored
    /// like [`Self::set_running_subagents`]. The live heartbeat keeps the row
    /// fresh while they run; an engine that stops beating took them with it.
    fn set_background_tasks(&self, chat_id: &str, tasks: Vec<zeron_proto::BackgroundTask>) {
        {
            let mut runtime = lock(&self.runtime_tasks);
            if tasks.is_empty() {
                runtime.remove(chat_id);
            } else {
                runtime.insert(chat_id.to_owned(), tasks);
            }
        }
        self.publish_background_tasks(chat_id);
    }

    /// The session row's background processes: its runtime's, then the
    /// commands its agent left running with `run_command`.
    fn publish_background_tasks(&self, chat_id: &str) {
        let mut tasks = lock(&self.runtime_tasks)
            .get(chat_id)
            .cloned()
            .unwrap_or_default();
        if let Some(commands) = lock(&self.command_tasks).get(chat_id) {
            tasks.extend(commands.iter().map(|c| c.task.clone()));
        }
        let session = {
            let mut statuses = lock(&self.statuses);
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            let tasks: Vec<_> = tasks
                .into_iter()
                .map(|mut task| {
                    if let Some(known) = entry.background_tasks.iter().find(|k| k.id == task.id) {
                        task.started_at = known.started_at.min(task.started_at);
                    }
                    task
                })
                .collect();
            if entry.background_tasks == tasks {
                return;
            }
            entry.background_tasks = tasks;
            entry.updated_at = Utc::now();
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
    }

    fn has_pending_steers(&self, chat_id: &str, run_id: &str) -> bool {
        lock(&self.runs)
            .get(chat_id)
            .filter(|h| h.run_id == run_id)
            .is_some_and(|h| !lock(&h.routed_steers).is_empty())
    }

    /// Publish the completion marker atomically with the settled status. Keep
    /// it on subsequent Working/heartbeat rows for coalesced and remote watches.
    /// `held_by_subagents`: the status is a parked turn's, Working only because
    /// background subagents are still streaming (see [`parked_status`]).
    fn set_status_with_completion(
        &self,
        chat_id: &str,
        status: SessionStatus,
        fresh_start: bool,
        completed_turn: Option<String>,
        held_by_subagents: bool,
        outcome: Option<DoneStatus>,
    ) {
        self.publish_status(
            chat_id,
            status,
            fresh_start,
            completed_turn,
            held_by_subagents,
            false,
            outcome,
        );
    }

    /// One publish, so no status watcher reads the compaction's Working as a turn.
    fn set_working_compacting(&self, chat_id: &str) {
        self.publish_status(
            chat_id,
            SessionStatus::Working,
            true,
            None,
            false,
            true,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_status(
        &self,
        chat_id: &str,
        status: SessionStatus,
        fresh_start: bool,
        completed_turn: Option<String>,
        held_by_subagents: bool,
        compacting: bool,
        outcome: Option<DoneStatus>,
    ) {
        let now = Utc::now();
        // While it waits on what it delegated, its turn's end isn't its own
        // (whatever harness ran it): the mark it would leave is held back.
        // (Looked up first: what changes meanwhile refreshes the row.)
        let delegated = self.delegated_waits(chat_id);
        let resumes = {
            let mut resuming = lock(&self.resuming);
            if status == SessionStatus::Working {
                resuming.remove(chat_id);
            }
            resuming.contains(chat_id)
        };
        let (mut completed_turn, mut outcome) = (completed_turn, outcome);
        if status == SessionStatus::Idle && delegated.is_some() {
            let mut held = lock(&self.held_ends);
            let end = held.entry(chat_id.to_owned()).or_insert_with(|| HeldEnd {
                since: now,
                completed_turn: None,
                outcome: None,
            });
            end.completed_turn = completed_turn.take().or(end.completed_turn.take());
            end.outcome = outcome.take().or(end.outcome.take());
        } else if let Some(end) = lock(&self.held_ends).remove(chat_id)
            && status == SessionStatus::Idle
        {
            completed_turn = completed_turn.or(end.completed_turn);
            outcome = outcome.or(end.outcome);
        }
        if status != SessionStatus::Idle {
            lock(&self.runtime_waits).remove(chat_id);
        }
        let waiting = (status == SessionStatus::Idle)
            .then(|| self.compose_waiting(chat_id, delegated))
            .flatten();
        let known = lock(&self.statuses).contains_key(chat_id);
        let stored = (!known).then(|| self.stored_session(chat_id)).flatten();
        let session = {
            let mut statuses = lock(&self.statuses);
            let entry = statuses
                .entry(chat_id.to_string())
                .or_insert_with(|| Session {
                    last_completed_turn: None,
                    chat_id: chat_id.to_string(),
                    device_id: self.device_id.clone(),
                    status,
                    held_by_subagents,
                    compacting: false,
                    background_tasks: Vec::new(),
                    started_at: None,
                    updated_at: now,
                    last_turn_outcome: None,
                    terminal_activity: None,
                    running_subagents: 0,
                    running_subagent_models: Vec::new(),
                    compact_plan: None,
                    compact_hold: None,
                    waiting: None,
                    blocked_on_wait: false,
                    goal: stored.as_ref().and_then(|s| s.goal.clone()),
                });
            // `started_at` is the elapsed-timer base and must only ever mean
            // "this turn". Entering Working from a settled state always
            // restamps (a steer into a parked session is a NEW turn — reusing
            // the old base showed the previous turn's 30min on send), and a
            // settled session drops its base entirely so no later reader can
            // resurrect a stale elapsed.
            let was_active = is_active(entry);
            let was = entry.status;
            // A wait is a parked turn's alone: any turn starting, asking or
            // failing ends it.
            entry.waiting = waiting;
            if status != SessionStatus::Working || !was_active {
                entry.blocked_on_wait = false;
            }
            if status == SessionStatus::Working
                && !was_active
                && !compacting
                && let Some(goal) = entry.goal.as_mut()
            {
                goal.paused = None;
            }
            if let Some(turn) = completed_turn {
                entry.last_completed_turn = Some(turn);
                // A completed turn is the retry gate a timed-out compaction waits on.
                lock(&self.compaction_timed_out).remove(chat_id);
            }
            entry.status = status;
            entry.held_by_subagents = held_by_subagents;
            entry.compacting |= compacting;
            if let Some(outcome) = outcome {
                entry.last_turn_outcome = Some(zeron_proto::NativeTurnOutcome {
                    status: outcome,
                    finished_at: now,
                    resumes: resumes && outcome == DoneStatus::Interrupted,
                });
            } else if status == SessionStatus::Errored {
                entry.last_turn_outcome = Some(zeron_proto::NativeTurnOutcome {
                    status: DoneStatus::Errored,
                    finished_at: now,
                    resumes: false,
                });
            } else if status == SessionStatus::Working && (fresh_start || !was_active) {
                entry.last_turn_outcome = None;
            }
            entry.updated_at = now;
            match status {
                SessionStatus::Working if fresh_start || !was_active => {
                    entry.started_at = Some(now);
                    if let Some(schedule) = self.resume_schedule.get() {
                        schedule.clear(chat_id);
                    }
                    self.begin_activity(chat_id);
                }
                SessionStatus::Working | SessionStatus::AwaitingInput => {}
                SessionStatus::Idle | SessionStatus::Errored => {
                    entry.started_at = None;
                    entry.compacting = false;
                    self.end_activity(chat_id);
                }
            }
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            // send_replace: keep the current value fresh even with no receivers,
            // so late WatchSessions subscribers see the last transition.
            self.sessions_tx.send_replace(list);
            (session, was)
        };
        let (session, was) = session;
        // Mirror the transition into the workspace doc's session-status row so
        // remote devices' sidebars show this run (staleness-checked client-side).
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
        // A chat put to sleep wakes the moment it starts asking for the
        // person, or fails: this engine hosts it, so it's the one to say so,
        // once, for every device. (An ask already open when it was put to
        // sleep is no such moment, so that one doesn't wake it.)
        if status != was
            && matches!(status, SessionStatus::AwaitingInput | SessionStatus::Errored)
            && let Some(ws) = self.workspace()
            && let Err(error) = ws.wake_chat(chat_id, now)
        {
            tracing::warn!(chat = %chat_id, %error, "couldn't wake a sleeping chat");
        }
    }

    /// Publish what `chat_id`'s agent waits on after its turn ended (`None`:
    /// no wait), mirrored like [`Self::set_background_tasks`]; the live
    /// heartbeat keeps the row fresh while the wait holds.
    fn set_waiting(&self, chat_id: &str, waiting: Option<zeron_proto::SessionWaiting>) {
        {
            let mut waits = lock(&self.runtime_waits);
            match waiting {
                Some(waiting) => waits.insert(chat_id.to_owned(), waiting),
                None => waits.remove(chat_id),
            };
        }
        self.publish_waiting(chat_id);
    }

    /// What `chat_id` delegated and hasn't been told of, when that holds it.
    fn delegated_waits(&self, chat_id: &str) -> Option<Vec<zeron_proto::WaitingOn>> {
        self.delegations.get()?.waiting_on(chat_id)
    }

    /// What a settled chat waits on: its runtime's background work, then the
    /// children it delegated to.
    fn compose_waiting(
        &self,
        chat_id: &str,
        delegated: Option<Vec<zeron_proto::WaitingOn>>,
    ) -> Option<zeron_proto::SessionWaiting> {
        let runtime = lock(&self.runtime_waits).get(chat_id).cloned();
        let Some(delegated) = delegated else {
            return runtime;
        };
        let mut waiting = runtime.unwrap_or_else(|| zeron_proto::SessionWaiting {
            since: lock(&self.held_ends).get(chat_id).map_or_else(Utc::now, |end| end.since),
            on: Vec::new(),
        });
        waiting.on.extend(delegated);
        Some(waiting)
    }

    /// See [`SessionsEngine::refresh_delegated`].
    fn refresh_delegated(&self, chat_id: &str) {
        let delegated = self.delegated_waits(chat_id);
        let row = lock(&self.statuses).get(chat_id).map(|s| (s.status, s.waiting.is_some()));
        match (row, delegated) {
            // This engine started into the wait: the chat's row is its own to
            // refresh from here on, with the marks its last one left.
            (None, Some(_)) => {
                if let Some(old) = self
                    .workspace()
                    .and_then(|ws| ws.read_sessions().ok())
                    .into_iter()
                    .flatten()
                    .find(|s| s.chat_id == chat_id && s.device_id == self.device_id)
                {
                    lock(&self.statuses).insert(
                        chat_id.to_owned(),
                        Session {
                            status: SessionStatus::Idle,
                            started_at: None,
                            running_subagents: 0,
                            background_tasks: Vec::new(),
                            terminal_activity: None,
                            waiting: None,
                            blocked_on_wait: false,
                            ..old
                        },
                    );
                }
                self.set_status(chat_id, SessionStatus::Idle, false);
            }
            // Nothing more is coming: the end stands.
            (Some((SessionStatus::Idle, _)), None) if lock(&self.held_ends).contains_key(chat_id) => {
                self.set_status(chat_id, SessionStatus::Idle, false);
            }
            (Some((SessionStatus::Idle, _)), _) => self.publish_waiting(chat_id),
            _ => {}
        }
    }

    /// The turn in flight does nothing but block on another chat (see
    /// [`Session::blocked_on_wait`]).
    fn set_blocked_on_wait(&self, chat_id: &str, blocked: bool) {
        self.change_row(chat_id, |row| {
            let changed = row.blocked_on_wait != blocked;
            row.blocked_on_wait = blocked;
            changed
        });
    }

    fn note_auth_blocking_wait(&self, chat_id: &str, wait_id: u64, active: bool) {
        let blocked = {
            let mut map = lock(&self.wait_state);
            let entry = map.entry(chat_id.to_owned()).or_default();
            if active {
                entry.auth_wait_ids.insert(wait_id);
            } else {
                entry.auth_wait_ids.remove(&wait_id);
            }
            let blocked = entry.is_blocked();
            if entry.auth_wait_ids.is_empty() && entry.open_tools == 0 {
                map.remove(chat_id);
            }
            blocked
        };
        self.set_blocked_on_wait(chat_id, blocked);
    }

    fn update_open_tools_wait_state(&self, chat_id: &str, open_tools: usize) {
        let blocked = {
            let mut map = lock(&self.wait_state);
            if open_tools == 0 && !map.contains_key(chat_id) {
                false
            } else {
                let entry = map.entry(chat_id.to_owned()).or_default();
                entry.open_tools = open_tools;
                let blocked = entry.is_blocked();
                if entry.auth_wait_ids.is_empty() && entry.open_tools == 0 {
                    map.remove(chat_id);
                }
                blocked
            }
        };
        self.set_blocked_on_wait(chat_id, blocked);
    }

    fn note_auth_tool_dispatch(
        &self,
        chat_id: &str,
        dispatch: zeron_mcp::AuthenticatedToolDispatch,
    ) {
        // Only CLI-transport dispatches can originate from a shell `Exec`
        // execution; native MCP tool calls already render their own typed
        // `ToolCall::Mcp` parts and must never be attached to an unrelated
        // shell command.
        if !dispatch.from_cli {
            return;
        }
        const MAX_DISPATCHES_PER_GRANT: usize = 64;
        {
            let mut map = lock(&self.auth_dispatches);
            let by_grant = map.entry(chat_id.to_owned()).or_default();
            let buf = by_grant.entry(dispatch.grant_id).or_default();
            if buf.dispatches.len() < MAX_DISPATCHES_PER_GRANT {
                buf.dispatches.push(ObservedCliDispatch { dispatch });
            } else {
                // Never silently lose privacy evidence: mark per-grant overflow
                // so `drive_run` fails closed across plausible executions.
                buf.overflowed = true;
            }
        }
        if let Some(wake) = lock(&self.dispatch_wakes).get(chat_id).cloned() {
            wake.notify_one();
        }
    }

    fn register_dispatch_wake(&self, chat_id: &str) -> Arc<tokio::sync::Notify> {
        let wake = Arc::new(tokio::sync::Notify::new());
        lock(&self.dispatch_wakes).insert(chat_id.to_owned(), wake.clone());
        wake
    }

    fn unregister_dispatch_wake(&self, chat_id: &str, wake: &Arc<tokio::sync::Notify>) {
        let mut map = lock(&self.dispatch_wakes);
        if map.get(chat_id).is_some_and(|w| Arc::ptr_eq(w, wake)) {
            map.remove(chat_id);
        }
    }

    fn clear_stale_auth_tool_dispatches(&self, chat_id: &str, active_grant_id: Option<u64>) {
        let mut map = lock(&self.auth_dispatches);
        let Some(by_grant) = map.get_mut(chat_id) else {
            return;
        };
        by_grant.retain(|grant_id, _| *grant_id == active_grant_id);
        if by_grant.is_empty() {
            map.remove(chat_id);
        }
    }

    fn take_auth_tool_dispatches(
        &self,
        chat_id: &str,
        active_grant_id: Option<u64>,
    ) -> DrainedCliDispatches {
        let mut map = lock(&self.auth_dispatches);
        let Some(by_grant) = map.get_mut(chat_id) else {
            return DrainedCliDispatches::default();
        };
        let drained = by_grant
            .remove(&active_grant_id)
            .map(|buf| DrainedCliDispatches {
                dispatches: buf.dispatches,
                overflowed: buf.overflowed,
            })
            .unwrap_or_default();
        if by_grant.is_empty() {
            map.remove(chat_id);
        }
        drained
    }

    fn publish_waiting(&self, chat_id: &str) {
        let waiting = self.compose_waiting(chat_id, self.delegated_waits(chat_id));
        self.change_row(chat_id, |row| {
            let waiting = waiting.filter(|_| row.status == SessionStatus::Idle).map(|mut waiting| {
                // (A wait that only changed what it's on began when it began.)
                if let Some(old) = &row.waiting {
                    waiting.since = waiting.since.min(old.since);
                }
                waiting
            });
            let changed = row.waiting != waiting;
            row.waiting = waiting;
            changed
        });
    }

    /// Change a status row in place, publishing and mirroring it when
    /// `change` says it changed.
    fn change_row(&self, chat_id: &str, change: impl FnOnce(&mut Session) -> bool) {
        let session = {
            let mut statuses = lock(&self.statuses);
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            if !change(entry) {
                return;
            }
            entry.updated_at = Utc::now();
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
    }

    fn set_compacting(&self, chat_id: &str, compacting: bool) {
        let session = {
            let mut statuses = lock(&self.statuses);
            let Some(entry) = statuses.get_mut(chat_id) else {
                return;
            };
            if entry.compacting == compacting {
                return;
            }
            entry.compacting = compacting;
            entry.updated_at = Utc::now();
            let session = entry.clone();
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list);
            session
        };
        if let Some(ws) = self.workspace() {
            ws.record_session(&session);
        }
    }

    fn set_compact_plan(&self, chat_id: &str, plan: Option<zeron_proto::CompactPlan>) {
        let mut statuses = lock(&self.statuses);
        let Some(entry) = statuses.get_mut(chat_id) else {
            return;
        };
        if entry.compact_plan == plan {
            return;
        }
        entry.compact_plan = plan;
        entry.updated_at = Utc::now();
        let mut list: Vec<Session> = statuses.values().cloned().collect();
        list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        self.sessions_tx.send_replace(list);
    }

    /// Leaves `updated_at` alone: `surface_idle_chats` reads it as the chat's last activity.
    fn set_compact_hold(&self, chat_id: &str, hold: Option<zeron_proto::CompactHold>) {
        let mut statuses = lock(&self.statuses);
        let Some(entry) = statuses.get_mut(chat_id) else {
            return;
        };
        if entry.compact_hold == hold {
            return;
        }
        entry.compact_hold = hold;
        let mut list: Vec<Session> = statuses.values().cloned().collect();
        list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        self.sessions_tx.send_replace(list);
    }

    /// The doc host, once wired. `None` before assembly or after retirement.
    fn doc_host(&self) -> Option<DocHost> {
        lock(&self.doc_host).clone()
    }

    /// A message the user already sent follows the turn that is ending
    /// (see [`crate::doc_host::ChatDocHandle::continues_with_sent_message`]).
    fn continues_with_sent_message(&self, chat_id: &str) -> bool {
        self.doc_host()
            .and_then(|host| host.open(chat_id).ok())
            .is_some_and(|handle| handle.continues_with_sent_message())
    }

    /// Whether a run of `harness_id` gets only Zeron's MCP servers, its own
    /// hidden: the person's choice in Settings → Providers (off until then).
    pub(super) fn zeron_mcp_only(&self, harness_id: HarnessId) -> bool {
        self.registry.zeron_mcp_only(harness_id)
    }

    /// How a run of `chat_id` is told to delegate: always in the background
    /// here, whatever Settings → General says.
    pub(super) fn delegation(&self, chat_id: &str) -> zeron_mcp::Delegation {
        if zeron_proto::voice::is_orchestrator_chat(chat_id) {
            return zeron_mcp::Delegation::Off;
        }
        match self
            .workspace()
            .and_then(|ws| ws.chat(chat_id).ok().flatten())
        {
            Some(chat)
                if chat.child_kind == Some(zeron_proto::ChildKind::Subagent)
                    || chat.delegation.is_some() =>
            {
                zeron_mcp::Delegation::Child
            }
            // A side chat is the person's conversation, and delegates to no one.
            Some(chat) if chat.child_kind.is_some() => zeron_mcp::Delegation::Off,
            _ => zeron_mcp::Delegation::Parent,
        }
    }

    /// [`SessionsEngine::ipc_port_ready`].
    async fn ipc_port_ready(&self, limit: std::time::Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            // (Made before the check: `notify_waiters` reaches a `Notified`
            // from its making, polled or not.)
            let rung = self.ipc_ready.notified();
            // (Acquire: the bearer, recorded before the port, is seen too.)
            if self.ipc_port.load(std::sync::atomic::Ordering::Acquire) != 0
                || self.ipc_none.load(std::sync::atomic::Ordering::Acquire)
            {
                return;
            }
            if tokio::time::timeout_at(deadline, rung).await.is_err() {
                return;
            }
        }
    }

    /// Zeron's own MCP server for a run of `chat_id`, stamped with the
    /// originating chat + device so the agent's side chats link back here.
    /// None when the engine serves neither its MCP endpoint nor an IPC port.
    ///
    /// With the engine's MCP endpoint up ([`SessionsEngine::serve_mcp_endpoint`]),
    /// the engine serves the tools itself: the run gets a token of its own
    /// ([`zeron_mcp::http::Grant`], returned beside the server and held for
    /// as long as the run lives), naming this chat and revoked when the run
    /// ends. Agents that speak HTTP MCP get the endpoint
    /// ([`zeron_proto::McpServer::http`]) and start no process; the rest get
    /// this binary's `mcp-proxy`, a few-MB stdio-to-HTTP forwarder. The token
    /// reaches what the agent-scoped IPC token reached, pinned to this chat.
    ///
    /// Without it (no endpoint bound): this binary's `zeron mcp`, dialing the
    /// engine's IPC port with the agent-scoped bearer
    /// (`{data_dir}/ipc-token-agent`, [`zeron_rpc::agent_allowed`]), handed
    /// over as a file PATH (`ZERON_IPC_TOKEN_FILE`) because some harnesses
    /// put this env on the command line (Claude's inline `--mcp-config`).
    ///
    /// `side_chats_only`: the run's provider launches without its own
    /// subagents, so all delegation goes through this server. `waits`: the
    /// runtime wakes its agent as background work ends
    /// ([`Harness::wakes_on_background`]), so the agent is offered
    /// `wait_on_background`.
    /// Agent names of currently ready pooled external MCP servers.
    pub(super) fn external_server_names(&self) -> Vec<String> {
        self.mcp_servers
            .get()
            .map(|m| m.external_pool().ready_server_names())
            .unwrap_or_default()
    }

    /// Choose how Zeron's tools reach a run of `(harness_id, request)`.
    ///
    /// By default (when the engine's loopback HTTP endpoint is serving and
    /// `ZERON_LEGACY_MCP` is unset):
    /// - Every harness (and Codex in `FullAccess`) runs **CLI-only** (`mcp = None`),
    ///   using `ZERON_RUN_FILE` + `zeron tool …` / `zeron mcp …` with compact
    ///   developer instructions (~150 tokens instead of 58 MCP tools / ~12k tokens).
    /// - Sandboxed Codex (`access != FullAccess`, where macOS Seatbelt blocks
    ///   loopback TCP from shell commands) gets the 2-tool compact MCP bridge
    ///   (`zeron_discover` + `zeron_call`, ~850 B total).
    pub(super) fn zeron_tools_mode(
        &self,
        harness_id: HarnessId,
        request: &RunRequest,
    ) -> ZeronToolsMode {
        self.zeron_tools_mode_for_access(
            harness_id,
            request.effective_access(),
            request.computer_control,
        )
    }

    pub(super) fn zeron_tools_mode_for_access(
        &self,
        harness_id: HarnessId,
        access: zeron_proto::AccessMode,
        computer_control: bool,
    ) -> ZeronToolsMode {
        if let Some(endpoint) = lock(&self.mcp_endpoint).as_ref() {
            if legacy_mcp_enabled() {
                return ZeronToolsMode::LegacyMcp;
            }
            if self.pictures_over_mcp(computer_control) {
                return ZeronToolsMode::LegacyMcp;
            }
            if harness_id == HarnessId::Codex && access != zeron_proto::AccessMode::FullAccess {
                return ZeronToolsMode::CompactBridge;
            }
            // Commit CLI-only ONLY when BOTH the `zeron` CLI shim is verified on
            // PATH AND the MCP endpoint has an active peer-authenticated local
            // transport (private Unix socket with SO_PEERCRED / LOCAL_PEERPID).
            // Otherwise fall back to a scoped native MCP transport rather than
            // advertising a replayable shell bearer.
            if !self.cli_shim_ready.load(std::sync::atomic::Ordering::Acquire)
                || !endpoint.has_peer_authenticated_transport()
            {
                return if harness_id == HarnessId::Codex {
                    ZeronToolsMode::CompactBridge
                } else {
                    ZeronToolsMode::LegacyMcp
                };
            }
            return ZeronToolsMode::CliOnly;
        }
        if self.ipc_port.load(std::sync::atomic::Ordering::Relaxed) != 0 {
            ZeronToolsMode::LegacyMcp
        } else {
            ZeronToolsMode::None
        }
    }

    fn allows_external_pool_calls_for(
        mode: ZeronToolsMode,
        access: zeron_proto::AccessMode,
    ) -> bool {
        mode == ZeronToolsMode::CliOnly || access == zeron_proto::AccessMode::FullAccess
    }

    fn include_managed_external_mcp_for(
        &self,
        mode: ZeronToolsMode,
        access: zeron_proto::AccessMode,
    ) -> bool {
        direct_mcp_enabled()
            || !Self::allows_external_pool_calls_for(mode, access)
            || lock(&self.mcp_endpoint).is_none()
    }

    /// Build the developer/system instructions for `mode` (used both to stamp a
    /// run and to check whether a warm start matches the current server list).
    pub(super) fn zeron_system_instructions(
        &self,
        chat_id: &str,
        mode: ZeronToolsMode,
        access: zeron_proto::AccessMode,
        side_chats_only: bool,
        waits: bool,
        computer_control: bool,
    ) -> Option<String> {
        let transport = match mode {
            ZeronToolsMode::CliOnly => zeron_mcp::ToolTransport::Cli,
            ZeronToolsMode::CompactBridge => zeron_mcp::ToolTransport::Bridge,
            ZeronToolsMode::LegacyMcp => zeron_mcp::ToolTransport::Mcp,
            ZeronToolsMode::None => return None,
        };
        let blocks: Vec<String> = [
            zeron_mcp::run_instructions(
                transport,
                waits,
                side_chats_only && transport != zeron_mcp::ToolTransport::Mcp,
                Self::allows_external_pool_calls_for(mode, access),
                &self.external_server_names(),
            ),
            self.run_guidance(chat_id, computer_control, &self.instructions_for(chat_id)),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }

    /// Build Zeron's tool transport (`mcp`, `grant`, `run_file`,
    /// `system_instructions`, `disable_native_subagents`) for a run or warm
    /// start of `chat_id`.
    pub(super) fn build_zeron_tools(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        request: &RunRequest,
        side_chats_only: bool,
        waits: bool,
    ) -> ZeronToolsSetup {
        let access = request.effective_access();
        let cwd = Some(request.cwd.clone());
        let mode = self.zeron_tools_mode_for_access(harness_id, access, request.computer_control);
        let computer_control = request.computer_control;
        let fallback_mcp = |compact_bridge: bool| {
            let allow_external_pool_calls =
                Self::allows_external_pool_calls_for(
                    if compact_bridge {
                        ZeronToolsMode::CompactBridge
                    } else {
                        ZeronToolsMode::LegacyMcp
                    },
                    access,
                );
            match self.zeron_mcp(
                chat_id,
                side_chats_only,
                waits,
                compact_bridge,
                access,
                cwd.clone(),
                allow_external_pool_calls,
            ) {
                Some((server, grant)) => {
                    let final_mode = if compact_bridge {
                        ZeronToolsMode::CompactBridge
                    } else {
                        ZeronToolsMode::LegacyMcp
                    };
                    ZeronToolsSetup {
                        mode: final_mode,
                        mcp: Some(server),
                        grant,
                        run_file: None,
                        include_managed_external_mcp: self
                            .include_managed_external_mcp_for(final_mode, access),
                        system_instructions: self.zeron_system_instructions(
                            chat_id,
                            final_mode,
                            access,
                            side_chats_only,
                            waits,
                            computer_control,
                        ),
                        disable_native_subagents: compact_bridge && side_chats_only,
                    }
                }
                None => ZeronToolsSetup {
                    mode: ZeronToolsMode::None,
                    mcp: None,
                    grant: None,
                    run_file: None,
                    include_managed_external_mcp: self
                        .include_managed_external_mcp_for(ZeronToolsMode::None, access),
                    system_instructions: None,
                    disable_native_subagents: false,
                },
            }
        };

        match mode {
            ZeronToolsMode::None => ZeronToolsSetup {
                mode,
                mcp: None,
                grant: None,
                run_file: None,
                include_managed_external_mcp: self
                    .include_managed_external_mcp_for(ZeronToolsMode::None, access),
                system_instructions: None,
                disable_native_subagents: false,
            },
            ZeronToolsMode::CliOnly => {
                let Some(endpoint) = lock(&self.mcp_endpoint).clone() else {
                    return fallback_mcp(false);
                };
                let delegation = self.delegation(chat_id);
                let origin = zeron_mcp::Origin {
                    chat_id: Some(chat_id.to_owned()),
                    device_id: Some(self.device_id.clone()),
                    side_chats_only,
                    waits_on_background: waits,
                    delegation,
                    compact_bridge: false,
                    access,
                    cwd: cwd.clone(),
                    allow_external_pool_calls: true,
                };
                match endpoint.grant(origin) {
                    Ok(grant) => {
                        if let Err(err) = grant.require_uds_peer_identity() {
                            tracing::warn!(
                                error = %err,
                                "peer-authenticated local transport unavailable for CLI-only tools; falling back to MCP transport"
                            );
                            return fallback_mcp(harness_id == HarnessId::Codex);
                        }
                        match grant.run_file() {
                            Ok(run_file) => ZeronToolsSetup {
                                mode,
                                mcp: None,
                                grant: Some(grant),
                                run_file: Some(run_file),
                                include_managed_external_mcp: self
                                    .include_managed_external_mcp_for(mode, access),
                                system_instructions: self.zeron_system_instructions(
                                    chat_id,
                                    mode,
                                    access,
                                    side_chats_only,
                                    waits,
                                    computer_control,
                                ),
                                disable_native_subagents: side_chats_only,
                            },
                            Err(err) => {
                                tracing::warn!(
                                    error = %err,
                                    "could not create per-run ZERON_RUN_FILE; falling back to MCP transport"
                                );
                                fallback_mcp(harness_id == HarnessId::Codex)
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "no token for CLI-only Zeron tools; falling back to MCP transport"
                        );
                        fallback_mcp(harness_id == HarnessId::Codex)
                    }
                }
            }
            ZeronToolsMode::CompactBridge => fallback_mcp(true),
            ZeronToolsMode::LegacyMcp => fallback_mcp(false),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn zeron_mcp(
        &self,
        chat_id: &str,
        side_chats_only: bool,
        waits: bool,
        compact_bridge: bool,
        access: zeron_proto::AccessMode,
        cwd: Option<String>,
        allow_external_pool_calls: bool,
    ) -> Option<(zeron_proto::McpServer, Option<zeron_mcp::http::Grant>)> {
        let command = crate::managed::mcp_executable()?.to_str()?.to_owned();
        let mut env: std::collections::BTreeMap<String, String> = [
            (zeron_proto::McpServer::CHAT_ID_ENV.to_owned(), chat_id.to_owned()),
            ("ZERON_DEVICE_ID".to_owned(), self.device_id.clone()),
        ]
        .into_iter()
        .collect();
        if side_chats_only {
            env.insert(
                zeron_proto::McpServer::SIDE_CHATS_ONLY_ENV.to_owned(),
                "1".to_owned(),
            );
        }
        if waits {
            env.insert(
                zeron_proto::McpServer::WAITS_ON_BACKGROUND_ENV.to_owned(),
                "1".to_owned(),
            );
        }
        if !allow_external_pool_calls {
            env.insert("ZERON_RESTRICT_EXTERNAL_POOL".to_owned(), "1".to_owned());
        }
        let delegation = self.delegation(chat_id);
        if let Some(value) = delegation.env_value() {
            env.insert(
                zeron_proto::McpServer::ASYNC_DELEGATION_ENV.to_owned(),
                value.to_owned(),
            );
        }
        let endpoint = lock(&self.mcp_endpoint).clone();
        if let Some(endpoint) = endpoint {
            let origin = zeron_mcp::Origin {
                chat_id: Some(chat_id.to_owned()),
                device_id: Some(self.device_id.clone()),
                side_chats_only,
                waits_on_background: waits,
                delegation,
                compact_bridge,
                access,
                cwd,
                allow_external_pool_calls,
            };
            match endpoint.grant(origin) {
                Ok(grant) => {
                    let url = endpoint.url();
                    env.insert(zeron_proto::McpServer::URL_ENV.to_owned(), url.clone());
                    env.insert(
                        zeron_proto::McpServer::TOKEN_ENV.to_owned(),
                        grant.token().to_owned(),
                    );
                    let headers = [(
                        "Authorization".to_owned(),
                        format!("Bearer {}", grant.token()),
                    )]
                    .into_iter()
                    .collect();
                    return Some((
                        zeron_proto::McpServer {
                            name: "zeron".into(),
                            command,
                            args: vec![MCP_PROXY_SUBCOMMAND.into()],
                            env,
                            http: Some(zeron_proto::McpHttp { url, headers }),
                        },
                        Some(grant),
                    ));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "no token for the agent MCP endpoint; using the stdio server");
                }
            }
        }
        let port = self.ipc_port.load(std::sync::atomic::Ordering::Relaxed);
        if port == 0 {
            return None;
        }
        if let Some(path) = self.agent_token_file().as_deref().and_then(|path| path.to_str()) {
            env.insert(
                zeron_rpc::ipc_auth::TOKEN_FILE_ENV.to_owned(),
                path.to_owned(),
            );
        }
        if let Some(secret) = lock(&self.runs)
            .get(chat_id)
            .map(|run| run.computer.secret.clone())
        {
            env.insert(zeron_rpc::COMPUTER_RUN_SECRET_ENV.to_owned(), secret);
        }
        Some((
            zeron_proto::McpServer {
                name: "zeron".into(),
                command,
                args: vec![
                    "mcp".into(),
                    "--chat".into(),
                    chat_id.to_owned(),
                    "--port".into(),
                    port.to_string(),
                ],
                env,
                http: None,
            },
            None,
        ))
    }

    /// Before a run's servers are collected: the vault's MCP connections
    /// listed again when stale, so one added on another device is there.
    pub(super) async fn refresh_mcp_servers_for_run(&self) {
        if let Some(mcp_servers) = self.mcp_servers.get() {
            mcp_servers.refresh_for_run().await;
        }
    }

    /// Inject the run-scoped stateless CLI config path (`ZERON_RUN_FILE`, a
    /// `0600` JSON file deleted and revoked when the run's
    /// [`zeron_mcp::http::Grant`] drops) so the agent can invoke `zeron tool …`
    /// and `zeron mcp …` in its shell with zero persistent connections, zero
    /// bearer exposure in process env, and a var name that survives Codex's
    /// `*KEY*`/`*SECRET*`/`*TOKEN*` shell env filter.
    #[cfg(test)]
    pub(super) fn inject_mcp_cli_env(
        &self,
        env: &mut std::collections::BTreeMap<String, String>,
        grant: Option<&zeron_mcp::http::Grant>,
    ) {
        let Some(grant) = grant else {
            return;
        };
        if lock(&self.mcp_endpoint).is_none() {
            return;
        }
        match grant.run_file() {
            Ok(path) => {
                env.insert(
                    zeron_proto::McpServer::RUN_FILE_ENV.into(),
                    path.to_string_lossy().into_owned(),
                );
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not create per-run Zeron CLI run file");
            }
        }
    }

    /// Collect extra MCP servers stamped directly onto an agent run.
    ///
    /// By default, managed external MCP servers are served through the
    /// engine-hosted [`crate::mcp_servers::pool::McpClientPool`] (reachable via
    /// the fast stateless `zeron mcp` CLI and the tiny `mcp_tools`/`mcp_call`
    /// fallback tools on the `zeron` MCP server) so harnesses stay lightweight
    /// with minimal token overhead and zero per-chat `mcp-proxy` processes.
    /// Setting `ZERON_DIRECT_MCP=1` opts back into direct per-server stamping.
    /// Allowed plugins' native MCP servers remain stamped directly; `"zeron"`
    /// is always reserved.
    pub(super) fn extra_mcp_servers(
        &self,
        origin: Option<&zeron_mcp::Origin>,
        include_managed_external: bool,
    ) -> (Vec<zeron_proto::McpServer>, Vec<zeron_mcp::http::Grant>) {
        let mut out = self
            .plugins
            .get()
            .map(crate::plugins::Plugins::native_mcp_servers)
            .unwrap_or_default();
        let mut grants = Vec::new();
        let mut seen: std::collections::HashSet<String> = out
            .iter()
            .map(|s| s.name.clone())
            .collect();
        seen.insert("zeron".to_owned());

        if include_managed_external
            && let Some(mcp_servers) = self.mcp_servers.get()
        {
            let endpoint = lock(&self.mcp_endpoint).clone();
            let (managed, managed_grants) =
                mcp_servers.extra_mcp_servers(endpoint.as_deref(), origin);
            for server in managed {
                if seen.insert(server.name.clone()) {
                    out.push(server);
                }
            }
            grants.extend(managed_grants);
        }
        (out, grants)
    }

    /// Stable digest of the `extra_mcp` servers that would be stamped right now
    /// for `(harness_id, request)` (built from the exact same logical server
    /// descriptors, independent of ephemeral grant tokens).
    pub(super) fn expected_extra_mcp_key(
        &self,
        harness_id: HarnessId,
        request: &RunRequest,
    ) -> [u8; 32] {
        let access = request.effective_access();
        let mode = self.zeron_tools_mode_for_access(harness_id, access, request.computer_control);
        let include = self.include_managed_external_mcp_for(mode, access);
        let mut out = self
            .plugins
            .get()
            .map(crate::plugins::Plugins::native_mcp_servers)
            .unwrap_or_default();
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|s| s.name.clone()).collect();
        seen.insert("zeron".to_owned());
        if include
            && let Some(mcp_servers) = self.mcp_servers.get()
        {
            let endpoint = lock(&self.mcp_endpoint).clone();
            for server in mcp_servers.extra_mcp_server_descriptors(endpoint.as_deref()) {
                if seen.insert(server.name.clone()) {
                    out.push(server);
                }
            }
        }
        extra_mcp_digest(&out)
    }

    fn workspace(&self) -> Option<crate::workspace_host::WorkspaceHost> {
        self.doc_host().and_then(|host| host.workspace().cloned())
    }

    fn chat_instance(&self, chat_id: &str, harness_id: HarnessId) -> Option<String> {
        self.workspace()
            .and_then(|ws| ws.chat_config(chat_id))
            .filter(|config| config.harness == harness_id)
            .and_then(|config| config.instance_id)
    }

    fn instance_harness(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
    ) -> Result<Option<Arc<dyn Harness>>, EngineError> {
        if self.chat_instance(chat_id, harness_id).is_none() {
            return Ok(None);
        }
        self.resolve_for_chat(chat_id, harness_id)
            .map(|(harness, _)| Some(harness))
    }

    fn instance_launch(&self, instance_id: Option<&str>) -> Option<zeron_proto::InstanceConfig> {
        self.provider_instances.get()?.launch_config(instance_id?)
    }

    fn instance_codex_home(&self, chat_id: &str) -> Option<std::path::PathBuf> {
        let id = self.chat_instance(chat_id, HarnessId::Codex)?;
        let store = self.provider_instances.get()?;
        store.launch_overrides(&id).ok()?.home
    }

    fn resolve_for_chat(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
    ) -> Result<(Arc<dyn Harness>, Option<String>), EngineError> {
        let Some(instance_id) = self.chat_instance(chat_id, harness_id) else {
            if harness_id == HarnessId::Acp {
                return Err(EngineError::Other(
                    "An ACP agent runs only as a provider instance; pick one for this chat.".into(),
                ));
            }
            return Ok((self.registry.resolve(harness_id)?, None));
        };
        let store = self.provider_instances.get().ok_or_else(|| {
            EngineError::Other(format!(
                "Provider instance '{instance_id}' is not set up on this device"
            ))
        })?;
        let harness = store.resolve(&self.registry, harness_id, &instance_id)?;
        Ok((harness, Some(instance_id)))
    }

    /// Sidebar freshness: push a message-persist preview into the chat's workspace row.
    fn note_message(&self, chat_id: &str, text: &str) {
        // (A wake is Zeron's, not a message anyone reads in a preview.)
        if text.is_empty() || zeron_proto::delegation::wake_notice(text).is_some() {
            return;
        }
        if let Some(ws) = self.workspace() {
            ws.note_message(chat_id, text);
        }
    }

    fn note_reply(&self, chat_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(ws) = self.workspace() {
            ws.note_reply(chat_id, text);
        }
    }

    fn note_history(&self, chat_id: &str, entries: &[SessionMessageEntry]) {
        let said = |reply: bool| {
            entries
                .iter()
                .rev()
                .filter(|e| !reply || e.role == MessageRole::Assistant)
                .find_map(|e| {
                    let text = entry_text(e);
                    (!text.is_empty()).then_some(text)
                })
        };
        if let Some(text) = said(false) {
            self.note_message(chat_id, &text);
        }
        if let Some(ws) = self.workspace() {
            ws.set_last_reply(chat_id, said(true).as_deref());
        }
    }

    /// Record the chat's harness-native session id (and its cwd): live-process
    /// cache plus the durable workspace chat row — the row is what survives an
    /// engine restart (zeron sessions.ts:1039).
    fn remember_harness_session(
        &self,
        chat_id: &str,
        session_id: &str,
        cwd: &str,
        harness: HarnessId,
    ) {
        if session_id.is_empty() {
            return;
        }
        lock(&self.pending_branches).insert(chat_id.to_string(), None);
        self.cache_harness_session(chat_id, session_id, cwd, harness);
    }

    /// Recovering an older session does not consume a later pending branch.
    fn cache_harness_session(
        &self,
        chat_id: &str,
        session_id: &str,
        cwd: &str,
        harness: HarnessId,
    ) {
        lock(&self.harness_sessions).insert(
            chat_id.to_string(),
            HarnessSessionRef {
                session_id: session_id.to_string(),
                cwd: cwd.to_string(),
                harness: Some(harness),
            },
        );
        if let Some(ws) = self.workspace() {
            ws.set_chat_harness_session(chat_id, session_id, cwd, Some(harness));
        }
    }

    // NB: there is deliberately no `forget_harness_session` anymore. The old
    // tombstone fired on "run died before SessionStarted", which — since the
    // ACP conversion made stale ids a harness-internal fallback — only ever
    // meant a child STARTUP failure, and permanently severed good
    // conversations (user incident 2026-08-13). A truly stale id simply
    // yields a fresh session whose SessionStarted overwrites the row. The
    // one in-memory tombstone left is the startup-crash retry's, set only
    // when the provider itself says the session is gone (`resume_rejected`).

    /// The session id to resume for a run of `harness` in `chat_id` launching
    /// from `cwd` (zeron sessions.ts:736, looked up on every dispatch):
    /// live-process cache → workspace chat row → journal scan (the crash path
    /// where the debounced row write never landed — SessionStarted/Done events
    /// are journaled per event, flushed immediately). Cwd-gated throughout:
    /// harness session stores are keyed by cwd, so a session created elsewhere
    /// never rides `--resume`. Owner-gated too: an id minted by another
    /// harness (the chat switched provider since) is meaningless to `harness`
    /// and never resumed. An empty stored id is the explicit tombstone — no
    /// resume, no falling through to staler sources.
    fn resume_for(&self, chat_id: &str, cwd: &str, harness: HarnessId) -> Option<String> {
        let cwd_ok = |session_cwd: &str| session_cwd_matches(session_cwd, cwd);
        if let Some(known) = lock(&self.harness_sessions).get(chat_id).cloned()
            && let Some(owner) = known.harness
        {
            return (!known.session_id.is_empty() && cwd_ok(&known.cwd) && owner == harness)
                .then_some(known.session_id);
        }
        if let Some(ws) = self.workspace()
            && let Some(stored) = ws.chat_harness_session(chat_id)
        {
            if stored.session_id.is_empty() {
                return None;
            }
            // Rows that predate the owner tag: the journal names the harness
            // that started the session. Resolve once and write the tag back so
            // later dispatches (and restarts) skip the scan.
            let owner = stored.harness.or_else(|| {
                let (id, session_cwd, owner) = self.journal_harness_session(chat_id)?;
                let owner = owner?;
                self.cache_harness_session(chat_id, &id, &session_cwd, owner);
                Some(owner)
            });
            let cwd_ok_row = cwd_ok(stored.cwd.as_deref().unwrap_or(""));
            if let Some(owner) = owner {
                lock(&self.harness_sessions).insert(
                    chat_id.to_string(),
                    HarnessSessionRef {
                        session_id: stored.session_id.clone(),
                        cwd: stored.cwd.clone().unwrap_or_default(),
                        harness: Some(owner),
                    },
                );
            }
            // Owner still unknown (journal pruned): the chat's own harness at
            // the time it was written is the best available guess.
            return (cwd_ok_row && owner.is_none_or(|owner| owner == harness))
                .then_some(stored.session_id);
        }
        let (session_id, session_cwd, owner) = self.journal_harness_session(chat_id)?;
        // Cache the journal hit (memory + row) so later dispatches skip the scan.
        if let Some(owner) = owner {
            self.cache_harness_session(chat_id, &session_id, &session_cwd, owner);
        }
        (cwd_ok(&session_cwd) && owner.is_none_or(|owner| owner == harness)).then_some(session_id)
    }

    /// The chat's stored resume id with its cwd and the harness that owns
    /// it — what a dispatch compares its own harness to, to notice the chat
    /// moved provider. Same source order as [`Self::resume_for`], without
    /// the cwd gate (the question is who ran last, not whether to resume).
    fn owned_session(&self, chat_id: &str) -> Option<HarnessSessionRef> {
        if let Some(known) = lock(&self.harness_sessions).get(chat_id).cloned()
            && known.harness.is_some()
        {
            return Some(known);
        }
        if let Some(ws) = self.workspace()
            && let Some(stored) = ws.chat_harness_session(chat_id)
        {
            if stored.session_id.is_empty() {
                return None;
            }
            let harness = stored
                .harness
                .or_else(|| self.journal_harness_session(chat_id)?.2)?;
            return Some(HarnessSessionRef {
                session_id: stored.session_id,
                cwd: stored.cwd.unwrap_or_default(),
                harness: Some(harness),
            });
        }
        let (session_id, cwd, harness) = self.journal_harness_session(chat_id)?;
        Some(HarnessSessionRef {
            session_id,
            cwd,
            harness: Some(harness?),
        })
    }

    /// `harness`'s own earlier session in a chat that changed provider, when
    /// the stored resume id belongs to another harness: switching back
    /// resumes it rather than starting over, so the provider keeps its native
    /// history and its prompt cache. Cwd-gated like [`Self::resume_for`].
    fn own_provider_session(doc: &SessionDoc, harness: HarnessId, cwd: &str) -> Option<String> {
        if !doc.provider_switched() {
            return None;
        }
        doc.provider_session(harness.as_str())
            .filter(|mark| !mark.session_id.is_empty() && session_cwd_matches(&mark.cwd, cwd))
            .map(|mark| mark.session_id)
    }

    /// Record `harness`'s session in a chat that changed provider, with the
    /// last transcript entry it has seen: `through` when the session has
    /// seen at least that far (its turn's own message, at SessionStarted),
    /// else the end of the transcript (its turn is done). A watermark never
    /// moves back within the same session.
    fn note_provider_session(
        doc: &SessionDoc,
        harness: HarnessId,
        session_id: &str,
        cwd: &str,
        through: Option<&str>,
    ) {
        if session_id.is_empty() || !doc.provider_switched() {
            return;
        }
        let entries = doc.read_entries().unwrap_or_default();
        let position = |id: &str| entries.iter().position(|entry| entry.id == id);
        let seen = match through {
            Some(id) => position(id).map(|_| id.to_owned()),
            None => entries.last().map(|entry| entry.id.clone()),
        };
        let previous = doc
            .provider_session(harness.as_str())
            .filter(|mark| mark.session_id == session_id);
        let seen = match (previous.and_then(|mark| mark.seen), seen) {
            (Some(old), Some(new)) if position(&old) > position(&new) => Some(old),
            (old, new) => new.or(old),
        };
        let mark = zeron_doc::ProviderSessionMark {
            session_id: session_id.to_owned(),
            cwd: cwd.to_owned(),
            seen,
        };
        if let Err(err) = doc.set_provider_session(harness.as_str(), &mark) {
            tracing::warn!(error = %err, "provider session record write failed");
        }
    }

    /// The chat's stored harness session and the cwd it was created under,
    /// ungated: a branch resumes the session where it lives, whatever the
    /// row's cwd says today. `None` for a tombstone or a chat that never ran.
    fn stored_harness_session(&self, chat_id: &str) -> Option<(String, String, Option<HarnessId>)> {
        if let Some(known) = lock(&self.harness_sessions).get(chat_id).cloned() {
            return (!known.session_id.is_empty()).then_some((
                known.session_id,
                known.cwd,
                known.harness,
            ));
        }
        if let Some(ws) = self.workspace()
            && let Some(stored) = ws.chat_harness_session(chat_id)
        {
            return (!stored.session_id.is_empty()).then_some((
                stored.session_id,
                stored.cwd.unwrap_or_default(),
                stored.harness,
            ));
        }
        self.journal_harness_session(chat_id)
    }

    /// Copy the chat's pending branch onto a request that resumes; a request
    /// starting fresh has nothing to cut.
    fn inject_branch(&self, chat_id: &str, request: &mut RunRequest) {
        if request.resume.is_none() {
            return;
        }
        if request.branch.is_none() {
            request.branch = self.pending_branch(chat_id);
        }
        request.forked_at = self.forked_at(chat_id);
    }

    fn forked_at(&self, chat_id: &str) -> Option<String> {
        let mut forked = lock(&self.forked_at);
        if let Some(at) = forked.get(chat_id) {
            return at.clone();
        }
        let at = self
            .journal
            .replay(chat_id, 0)
            .ok()?
            .into_iter()
            .filter_map(|(_, event)| match event {
                AgentEvent::BranchPending { forked_at, .. } => forked_at,
                _ => None,
            })
            .last();
        forked.insert(chat_id.to_string(), at.clone());
        at
    }

    /// The branch the chat's next run must apply: the live map, else the
    /// journal (a `BranchPending` newer than the last `SessionStarted`).
    fn pending_branch(&self, chat_id: &str) -> Option<SessionBranch> {
        let mut branches = lock(&self.pending_branches);
        if let Some(branch) = branches.get(chat_id) {
            return branch.clone();
        }
        let events = self.journal.replay(chat_id, 0).ok()?;
        let mut pending = None;
        for (_, event) in events {
            match event {
                AgentEvent::BranchPending { keep, drop, .. } => {
                    pending = Some(SessionBranch { keep, drop })
                }
                AgentEvent::SessionStarted { .. } => pending = None,
                _ => {}
            }
        }
        branches.insert(chat_id.to_string(), pending.clone());
        pending
    }

    fn set_pending_branch(&self, chat_id: &str, branch: SessionBranch, forked_at: Option<String>) {
        lock(&self.pending_branches).insert(chat_id.to_string(), Some(branch.clone()));
        if forked_at.is_some() {
            lock(&self.forked_at).insert(chat_id.to_string(), forked_at.clone());
        }
        self.publish(
            chat_id,
            &AgentEvent::BranchPending {
                keep: branch.keep,
                drop: branch.drop,
                forked_at,
            },
        );
    }

    /// Explicit "do not resume": the next run starts a fresh harness session.
    fn tombstone_harness_session(&self, chat_id: &str, cwd: &str) {
        lock(&self.pending_branches).insert(chat_id.to_string(), None);
        lock(&self.harness_sessions).insert(
            chat_id.to_string(),
            HarnessSessionRef {
                session_id: String::new(),
                cwd: cwd.to_string(),
                harness: None,
            },
        );
        if let Some(ws) = self.workspace() {
            ws.set_chat_harness_session(chat_id, "", cwd, None);
        }
        self.publish(chat_id, &AgentEvent::SessionTombstoned {});
    }

    /// Whether the chat's stored session is the explicit tombstone: the next
    /// run starts fresh even though the doc may hold a conversation.
    fn session_tombstoned(&self, chat_id: &str) -> bool {
        if let Some(known) = lock(&self.harness_sessions).get(chat_id) {
            return known.session_id.is_empty();
        }
        self.workspace()
            .and_then(|ws| ws.chat_harness_session(chat_id))
            .is_some_and(|stored| stored.session_id.is_empty())
    }

    /// Every doc entry's harness anchor from the journal, latest per entry.
    fn anchors(&self, chat_id: &str) -> Anchors {
        let mut anchors = Anchors::default();
        if let Ok(events) = self.journal.replay(chat_id, 0) {
            for (_, event) in events {
                match event {
                    AgentEvent::Anchor {
                        id,
                        entry_id: Some(entry_id),
                        ..
                    } => {
                        anchors.dead.remove(&entry_id);
                        anchors.live.insert(entry_id, id);
                    }
                    AgentEvent::SessionTombstoned {} => {
                        anchors
                            .dead
                            .extend(anchors.live.drain().map(|(entry_id, _)| entry_id));
                    }
                    _ => {}
                }
            }
        }
        anchors
    }

    /// The last harness session id named anywhere in the chat's journal, with
    /// the cwd and harness of the `SessionStarted` that governs it.
    /// `Done.session_id` inherits both from the most recent `SessionStarted`
    /// (same run).
    ///
    /// Walks the journal newest-first and stops at the answer, so boot recovery
    /// doesn't load whole multi-MB journals: the newest non-empty id wins, and a
    /// `Done` id takes the cwd and harness of the nearest earlier
    /// `SessionStarted` (any id).
    fn journal_harness_session(
        &self,
        chat_id: &str,
    ) -> Option<(String, String, Option<HarnessId>)> {
        let warn = |err: crate::run_journal::JournalError| {
            tracing::warn!(chat = %chat_id, error = %err, "journal scan for harness session failed");
        };
        let events = match self.journal.events_rev(chat_id) {
            Ok(events) => events,
            Err(err) => {
                warn(err);
                return None;
            }
        };
        // A `Done` id seen first, still waiting for its run's `SessionStarted` cwd.
        let mut done_id: Option<String> = None;
        for item in events {
            let (seq, event) = match item {
                Ok(item) => item,
                Err(err) => {
                    warn(err);
                    return None;
                }
            };
            if seq == 0 {
                continue; // `replay(_, 0)` (the old full scan) never yielded seq 0
            }
            match event {
                AgentEvent::SessionStarted {
                    session_id,
                    cwd,
                    harness,
                    ..
                } => {
                    if let Some(id) = done_id {
                        return Some((id, cwd, Some(harness)));
                    }
                    if !session_id.is_empty() {
                        return Some((session_id, cwd, Some(harness)));
                    }
                }
                AgentEvent::Done {
                    session_id: Some(session_id),
                    ..
                } if done_id.is_none() && !session_id.is_empty() => {
                    done_id = Some(session_id);
                }
                _ => {}
            }
        }
        done_id.map(|id| (id, String::new(), None))
    }

    /// Whether the engine's shutdown is what ends `run_id`'s turn: it was
    /// working when the shutdown began and no Stop has claimed it since (see
    /// [`SessionsEngine::shutdown`]). Marks the chat for the next boot if so
    /// — here, as the turn ends, so one that finished on its own while the
    /// shutdown was busy elsewhere is never picked back up.
    fn mark_shutdown_cut(&self, chat_id: &str, run_id: &str) -> bool {
        let cut = self
            .shutting_down
            .load(std::sync::atomic::Ordering::Acquire)
            && lock(&self.runs).get(chat_id).is_some_and(|h| {
                h.run_id == run_id && h.shutdown_cut.load(std::sync::atomic::Ordering::Acquire)
            });
        if cut {
            self.journal.note_shutdown_interrupt(chat_id, now_ms());
            lock(&self.resuming).insert(chat_id.to_owned());
        }
        cut
    }

    /// Whether the provider has said it no longer has `chat_id`'s session
    /// `session_id` (see [`Self::reject_resume`]).
    fn resume_was_rejected(&self, chat_id: &str, session_id: &str) -> bool {
        lock(&self.rejected_resumes)
            .get(chat_id)
            .is_some_and(|ids| ids.contains(session_id))
    }

    /// The provider no longer has `session_id`: the chat's next run of
    /// `harness` starts a fresh session, and says so in the transcript.
    fn reject_resume(
        &self,
        chat_id: &str,
        session_id: Option<&str>,
        harness: HarnessId,
        cwd: &str,
    ) {
        // The "do not resume" tombstone: the fresh run's SessionStarted
        // replaces it, and nothing durable is lost if that run fails too (a
        // restart re-reads the stored id).
        lock(&self.harness_sessions).insert(
            chat_id.to_string(),
            HarnessSessionRef {
                session_id: String::new(),
                cwd: cwd.to_string(),
                harness: Some(harness),
            },
        );
        if let Some(id) = session_id.filter(|id| !id.is_empty()) {
            lock(&self.rejected_resumes)
                .entry(chat_id.to_string())
                .or_default()
                .insert(id.to_string());
        }
        lock(&self.fresh_start_notices).insert(chat_id.to_string());
    }

    /// Whether the last turn journaled for `chat_id` is one the shutdown cut
    /// off: its last `Done` carries [`SHUTDOWN_NOTE`].
    fn ended_by_shutdown(&self, chat_id: &str) -> bool {
        let Ok(events) = self.journal.events_rev(chat_id) else {
            return false;
        };
        events
            .map_while(Result::ok)
            .find_map(|(_, event)| match event {
                AgentEvent::Done { status, error, .. } => Some((status, error)),
                _ => None,
            })
            .is_some_and(|(status, error)| {
                status == DoneStatus::Interrupted && error.as_deref() == Some(SHUTDOWN_NOTE)
            })
    }

    /// Whether `message_id`'s dispatch is `chat_id`'s pending revival.
    fn reviving(&self, chat_id: &str, message_id: &str) -> bool {
        lock(&self.revivals)
            .get(chat_id)
            .is_some_and(|revival| revival.message_id == message_id)
    }

    fn user_stop_count(&self, chat_id: &str) -> u64 {
        lock(&self.user_stops).get(chat_id).copied().unwrap_or(0)
    }

    /// End a start retry that will not run (see `dispatch_inner`): its turn
    /// ends interrupted, and is marked for the next boot when it was the
    /// shutdown, not a Stop, that overtook it.
    fn abandon_retry(&self, chat_id: &str, cut_by_shutdown: bool) {
        let cut = cut_by_shutdown
            && self
                .revive_after_shutdown
                .load(std::sync::atomic::Ordering::Acquire);
        if cut {
            self.journal.note_shutdown_interrupt(chat_id, now_ms());
        }
        lock(&self.fresh_start_notices).remove(chat_id);
        self.publish(
            chat_id,
            &AgentEvent::Done {
                status: DoneStatus::Interrupted,
                result: None,
                error: cut.then(|| SHUTDOWN_NOTE.into()),
                session_id: None,
            },
        );
        self.set_status_with_completion(
            chat_id,
            SessionStatus::Idle,
            false,
            None,
            false,
            Some(DoneStatus::Interrupted),
        );
    }

    /// Withdraw `chat_id`'s pending revival of `message_id`, if still unclaimed.
    fn drop_revival(&self, chat_id: &str, message_id: &str) {
        let mut revivals = lock(&self.revivals);
        if revivals
            .get(chat_id)
            .is_some_and(|revival| revival.message_id == message_id)
        {
            revivals.remove(chat_id);
        }
    }

    fn remove_run(&self, chat_id: &str, run_id: &str) -> bool {
        let removed = {
            let mut runs = lock(&self.runs);
            if runs.get(chat_id).is_some_and(|h| h.run_id == run_id) {
                runs.remove(chat_id);
                true
            } else {
                false
            }
        };
        if removed {
            // The harness process owned them; they died with it.
            self.set_background_tasks(chat_id, Vec::new());
        }
        removed
    }
}

// ── compaction ──────────────────────────────────────────────────────────────

/// A routine compaction runs tens of seconds (37s measured live on claude
/// 2.1.273), but a long 1M-window chat can take several minutes; past this
/// the chat is released and a retry is refused until its next completed turn.
const COMPACT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
const BACKGROUND_WORK_REFUSAL: &str = "Compacting this chat restarts its agent's process, which would end the background work still running. Stop that work, or wait for it to finish, then compact again.";

/// Releases the chat's one-compaction-at-a-time reservation on every exit path.
struct CompactionReservation {
    inner: Arc<Inner>,
    chat_id: String,
    run_id: Option<String>,
}

impl Drop for CompactionReservation {
    fn drop(&mut self) {
        if let Some(run_id) = &self.run_id
            && self.inner.remove_run(&self.chat_id, run_id)
        {
            self.inner
                .set_status(&self.chat_id, SessionStatus::Idle, false);
        }
        lock(&self.inner.compacting).remove(&self.chat_id);
    }
}

#[derive(Default)]
struct CompactionDrain {
    /// `(pre_tokens, post_tokens)` from the harness's compaction boundary.
    compacted: Option<(Option<u64>, Option<u64>)>,
    result: Option<String>,
    failure: Option<String>,
}

/// Consume a compaction run's stream. Deliberately NOT the transcript fold:
/// nothing here is journaled, broadcast or written as a message part.
async fn drain_compaction(
    inner: &Arc<Inner>,
    chat_id: &str,
    harness_id: HarnessId,
    run_cwd: &str,
    mut stream: futures::stream::BoxStream<'static, Result<AgentEvent, HarnessError>>,
    cancel: &mut watch::Receiver<bool>,
) -> CompactionDrain {
    let mut drain = CompactionDrain::default();
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(15));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let event = tokio::select! {
            // A compaction is one long silence, and the UI's staleness gate
            // would read an untouched Working row as no longer busy.
            _ = heartbeat.tick() => {
                inner.touch_session(chat_id);
                continue;
            }
            // Both ends below leave no boundary and no result: without an
            // explicit failure they would settle as the benign
            // "Nothing to compact" notice.
            _ = cancel.changed() => {
                drain.failure = Some(COMPACTION_INTERRUPTED.into());
                break;
            }
            next = stream.next() => match next {
                Some(Ok(event)) => event,
                Some(Err(err)) => {
                    drain.failure = Some(err.to_string());
                    break;
                }
                None => {
                    drain.failure = Some("harness stream ended without Done".into());
                    break;
                }
            },
        };
        match event {
            AgentEvent::Compacted {
                pre_tokens,
                post_tokens,
            } => drain.compacted = Some((pre_tokens, post_tokens)),
            AgentEvent::SessionStarted {
                session_id, cwd, ..
            } => inner.remember_harness_session(chat_id, &session_id, &cwd, harness_id),
            AgentEvent::Error { message } => {
                drain.failure = Some(message);
                break;
            }
            AgentEvent::Done {
                status,
                session_id,
                result,
                error,
            } => {
                if let Some(session_id) = &session_id {
                    inner.remember_harness_session(chat_id, session_id, run_cwd, harness_id);
                }
                drain.failure = error.or_else(|| {
                    (status == DoneStatus::Interrupted).then(|| COMPACTION_INTERRUPTED.into())
                });
                drain.result = result;
                break;
            }
            _ => {}
        }
    }
    drain
}

fn queued_compaction(
    inner: &Inner,
    chat_id: &str,
    run_id: &str,
) -> Option<Arc<Mutex<Option<QueuedCompaction>>>> {
    lock(&inner.runs)
        .get(chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| h.compaction.clone())
}

fn record_compaction(
    doc: &SessionDoc,
    device_id: &str,
    note: &CompactionNote,
    pre_tokens: Option<u64>,
    post_tokens: Option<u64>,
) -> Result<(String, zeron_doc::CompactionRecord), DocError> {
    // Read the window BEFORE clearing: the meter stores tokens and window
    // as one atomic value, so the clear takes the window with it.
    let window = doc.context_usage().and_then(|usage| usage.window);
    let id = new_id();
    let record = zeron_doc::CompactionRecord {
        pre_tokens,
        post_tokens,
        duration_ms: note.started.map(|at| at.elapsed().as_millis() as u64),
        carried: None,
        summary: None,
        focus: note.focus.clone(),
    };
    doc.push_message(&SessionMessageEntry {
        id: id.clone(),
        role: MessageRole::System,
        parts: vec![
            MessagePart::Text {
                id: "t0".into(),
                text: compaction_note(note.label, pre_tokens, post_tokens),
            },
            MessagePart::Compaction {
                id: COMPACTION_PART.into(),
                record: record.clone(),
            },
        ],
        created_at: now_ms(),
        device_id: device_id.to_string(),
        status: Some(MessageStatus::Complete),
        continuation_of: None,
        from_chat_id: None,
        fork_import: false,
        answers_request_id: None,
        duration_ms: None,
    })?;
    doc.clear_context_usage()?;
    doc.reset_context_baseline()?;
    if let Some(post_tokens) = post_tokens {
        doc.update_context_usage(Some(post_tokens), window)?;
        // Else the baseline reads 0 until the next turn reports usage, and the message that starts it is reminded early.
        doc.settle_context_baseline(post_tokens)?;
    }
    Ok((id, record))
}

/// The CLI may write its summary to disk a beat after the boundary frame reaches us.
const SUMMARY_READ_DELAYS: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(200),
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(3),
];

const COMPACTION_PART: &str = "compaction";

fn attach_compaction_summary(
    inner: &Arc<Inner>,
    harness: &Arc<dyn Harness>,
    chat_id: &str,
    (entry_id, record): (String, zeron_doc::CompactionRecord),
) {
    let (Some(pre_tokens), Some((session_id, _, _))) =
        (record.pre_tokens, inner.stored_harness_session(chat_id))
    else {
        return;
    };
    let (inner, harness, chat_id) = (inner.clone(), harness.clone(), chat_id.to_string());
    tokio::spawn(async move {
        for delay in SUMMARY_READ_DELAYS {
            tokio::time::sleep(delay).await;
            let (harness, session_id) = (harness.clone(), session_id.clone());
            let summary = tokio::task::spawn_blocking(move || {
                harness.compaction_summary(&session_id, pre_tokens)
            })
            .await
            .ok()
            .flatten();
            let Some(summary) = summary else {
                continue;
            };
            let part = MessagePart::Compaction {
                id: COMPACTION_PART.into(),
                record: zeron_doc::CompactionRecord {
                    summary: Some(summary),
                    ..record
                },
            };
            if let Some(Err(err)) = inner
                .doc_host()
                .and_then(|host| host.open(&chat_id).ok())
                .map(|handle| handle.update_record_part(&entry_id, &part))
            {
                tracing::warn!(chat = %chat_id, error = %err, "compaction summary write failed");
            }
            return;
        }
    });
}

/// The system entry's text: the boundary, plus the harness's own before/after
/// when it reported both.
const COMPACTED_NOTE: &str = "Context compacted";
const COMPACTED_WINDOW_NOTE: &str = "Compacted, window full";
const COMPACTED_IDLE_NOTE: &str = "Compacted while idle, before the prompt cache expired";
const COMPACTED_AGENT_NOTE: &str = "Agent compacted";
const COMPACTION_INTERRUPTED: &str = "Context compaction was interrupted.";
const LIMIT_RESET_FOCUS: &str = "This turn was cut off by a usage limit and resumes right after this compaction. Keep what the last turn was doing, its unfinished steps, and any work still running.";

fn unsent_note(continue_with: &str) -> String {
    format!(
        "Your compaction's continueWith was not sent because this message reached you first. It was: {continue_with}"
    )
}

pub(crate) enum AgentCompactRun {
    Compacted(CompactOutcome),
    Declined(String),
}

fn compaction_note(note: &str, pre_tokens: Option<u64>, post_tokens: Option<u64>) -> String {
    match (pre_tokens, post_tokens) {
        (Some(pre), Some(post)) => format!(
            "{note} · {} → {} tokens",
            format_tokens(pre),
            format_tokens(post)
        ),
        _ => note.into(),
    }
}


fn format_tokens(tokens: u64) -> String {
    if tokens >= 1000 {
        format!("{:.1}k", tokens as f64 / 1000.0)
    } else {
        tokens.to_string()
    }
}

// ── run task ────────────────────────────────────────────────────────────────

/// Which provider session a side chat's prompt goes to.
#[derive(Clone, Copy)]
enum ProviderSession<'a> {
    /// A new provider session: it holds none of the transcript.
    Fresh,
    /// An existing one (id when known): it holds the fork's own turns.
    Continued(Option<&'a str>),
}

/// A run's provider session now holds the fork history its own prompt
/// carried (steers record theirs when confirmed, not here).
fn note_fork_history_session(doc: &SessionDoc, carried: bool, session_id: &str) {
    if carried && !session_id.is_empty() {
        let _ = doc.set_fork_history_session(session_id);
    }
}

/// Whether a session created in `session_cwd` may resume for a run in `cwd`:
/// the same directory, however it is spelled. An agent reports where it runs
/// with symlinks resolved (`/private/var/…` for `/var/…` on macOS), and until
/// a turn's Done restores the request's spelling a mid-turn crash leaves that
/// one stored — a string compare then started the resumed run in a fresh
/// session, its history gone. Empty = not recorded, never a mismatch.
fn session_cwd_matches(session_cwd: &str, cwd: &str) -> bool {
    session_cwd.is_empty()
        || session_cwd == cwd
        || std::fs::canonicalize(session_cwd)
            .is_ok_and(|a| std::fs::canonicalize(cwd).is_ok_and(|b| a == b))
}

/// Ceiling on the prior conversation replayed into a provider session that
/// lacks it. Characters of serialized history, not tokens: roughly 20k
/// tokens, small enough to leave every supported model room to work.
const HISTORY_REPLAY_CHARS: usize = 80_000;
/// One message's replayed text is cut past this, keeping its head.
const HISTORY_MESSAGE_CHARS: usize = 8_000;
/// A replayed tool call keeps only this much of its output.
const HISTORY_TOOL_OUTPUT_CHARS: usize = 600;

/// `text` cut to `max` characters on a char boundary, with a marker when cut.
fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}… [truncated]", &text[..cut]),
        None => text.to_owned(),
    }
}

impl Inner {
    /// Note that `chat_id` is about to run on `harness_id` although its last
    /// turn ran on another harness: the chat's latest seam names it, or
    /// (before any switch) the stored resume id's owner. Writes the transcript
    /// seam once; the foreign session id itself is turned away by
    /// [`Self::resume_for`]. On the first switch, the outgoing provider's
    /// session is recorded as having seen the whole transcript so far, so a
    /// switch back can resume it.
    // Upstream's switch seam; the fork switches through provider_switch::apply instead.
    #[allow(dead_code)]
    fn note_provider_switch(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        doc: &ChatDocHandle,
        before_message_id: Option<&str>,
    ) {
        let entries = doc.doc().read_entries().unwrap_or_default();
        let owned = || self.owned_session(chat_id);
        let previous = match crate::doc_host::latest_switch(&entries) {
            Some(to) => to,
            None => owned().and_then(|known| known.harness),
        };
        let Some(previous) = previous else {
            return;
        };
        if previous == harness_id {
            return;
        }
        if !doc.doc().provider_switched()
            && let Some(known) = owned().filter(|known| known.harness == Some(previous))
            && !known.session_id.is_empty()
            && let Err(err) = doc.doc().set_provider_session(
                previous.as_str(),
                &zeron_doc::ProviderSessionMark {
                    session_id: known.session_id,
                    cwd: known.cwd,
                    // Not the message that triggers this switch (written
                    // before dispatch), nor any other it never answered: a
                    // switch back must replay them.
                    seen: entries
                        .iter()
                        .rposition(|entry| entry.role != zeron_doc::MessageRole::User)
                        .map(|ix| entries[ix].id.clone()),
                },
            )
        {
            tracing::warn!(chat = %chat_id, error = %err, "provider session record write failed");
        }
        let label = |id: HarnessId| {
            self.registry
                .descriptors()
                .into_iter()
                .find(|d| d.id == id)
                .map_or_else(|| id.as_str().to_owned(), |d| d.name)
        };
        match doc.write_provider_switch(
            (previous, &label(previous)),
            (harness_id, &label(harness_id)),
            now_ms(),
            before_message_id,
        ) {
            Ok(true) => tracing::info!(
                chat = %chat_id,
                from = previous.as_str(),
                to = harness_id.as_str(),
                "chat switched provider"
            ),
            Ok(false) => {}
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "provider switch marker write failed");
            }
        }
    }

    /// `prompt` with the conversation a side chat's provider session lacks in
    /// front of it, or `None` when it lacks nothing. A fresh session gets the
    /// whole transcript (`current` excluded); a continued one only the fork's
    /// copied history before the seam, until that went out to that session.
    /// Native commands are never wrapped: providers route a leading `/name`.
    fn fork_history_prompt(
        &self,
        chat_id: &str,
        doc: &SessionDoc,
        harness_id: HarnessId,
        prompt: &str,
        current: Option<&str>,
        provider: ProviderSession<'_>,
    ) -> Option<String> {
        if native_command(prompt, harness_id)
            || !self
                .workspace()
                .and_then(|ws| ws.chat(chat_id).ok().flatten())
                .is_some_and(|chat| chat.created_by_chat_id.is_some())
        {
            return None;
        }
        let entries: Vec<_> = doc
            .read_entries()
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| Some(entry.id.as_str()) != current)
            .collect();
        // created_by_chat_id also marks threads an agent opened, which copy
        // no history; only a fork carries the seam.
        let seam = entries.iter().position(|entry| {
            entry
                .parts
                .iter()
                .any(|part| matches!(part, zeron_doc::MessagePart::Fork { .. }))
        })?;
        let end = match provider {
            ProviderSession::Fresh => entries.len(),
            ProviderSession::Continued(session) => {
                let delivered = doc.fork_history_session();
                if session.is_some() && delivered.as_deref() == session {
                    return None;
                }
                seam
            }
        };
        format_history_prompt(
            &entries[..end],
            prompt,
            "Continue this side conversation using the following prior conversation as context.",
        )
    }

    /// `prompt` wrapped with the chat's prior transcript (`current` excluded)
    /// for recovering into a fresh provider session when the old one is lost
    /// or corrupted. Returns `None` for native slash commands or empty history.
    fn recovery_history_prompt(
        &self,
        doc: &SessionDoc,
        harness_id: HarnessId,
        prompt: &str,
        current: Option<&str>,
    ) -> Option<String> {
        if native_command(prompt, harness_id) {
            return None;
        }
        let mut entries = doc.read_entries().unwrap_or_default();
        entries.retain(|entry| Some(entry.id.as_str()) != current);
        format_history_prompt(
            &entries,
            prompt,
            "Your previous session could not be restored, so this turn is continuing in a fresh session. The earlier conversation is below as context; answer the final request as the direct continuation of that conversation. Tool calls listed below ran in the previous session — do not assume their state is still live.",
        )
    }
}

/// Format `entries` within [`HISTORY_REPLAY_CHARS`] (newest messages win) in
/// front of `prompt`, or `None` if `entries` carry no replayable text/tools.
fn format_history_prompt(
    entries: &[zeron_doc::SessionMessageEntry],
    prompt: &str,
    intro: &str,
) -> Option<String> {
    let history: Vec<_> = entries
        .iter()
        .map(|entry| {
            let text = entry
                .parts
                .iter()
                .filter_map(|part| match part {
                    zeron_doc::MessagePart::Text { text, .. } => Some(text.clone()),
                    zeron_doc::MessagePart::Tool {
                        call,
                        output,
                        privacy_suppressed,
                        ..
                    } => {
                        let is_zeron_cli = matches!(
                            call,
                            zeron_proto::ToolCall::Exec { command }
                                if zeron_proto::delegation::contains_zeron_cli_invocation(command)
                        );
                        let suppress = *privacy_suppressed || is_zeron_cli;
                        let sanitized = if suppress
                            && !is_zeron_cli
                            && matches!(call, zeron_proto::ToolCall::Exec { .. })
                        {
                            zeron_proto::ToolCall::Exec {
                                command: "zeron [redacted]".into(),
                            }
                        } else {
                            sanitize_tool_call(call)
                        };
                        let suppress_output =
                            suppress || !matches!(sanitized, zeron_proto::ToolCall::Exec { .. });
                        let shown_output = if suppress_output {
                            ""
                        } else {
                            output.as_deref().unwrap_or_default()
                        };
                        Some(format!(
                            "Tool: {}\n{}",
                            serde_json::to_string(&sanitized).unwrap_or_default(),
                            clip_chars(shown_output, HISTORY_TOOL_OUTPUT_CHARS)
                        ))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            (entry.role, clip_chars(&text, HISTORY_MESSAGE_CHARS))
        })
        .filter(|(_, text)| !text.is_empty())
        .map(|(role, text)| serde_json::json!({ "role": role, "text": text }))
        .collect();
    // Newest messages win the budget: what was just said matters most.
    let mut budget = HISTORY_REPLAY_CHARS;
    let mut kept = history
        .iter()
        .rev()
        .take_while(|message| {
            let cost = message.to_string().len();
            let fits = cost <= budget;
            budget = budget.saturating_sub(cost);
            fits
        })
        .count();
    // A single message over the whole budget still goes out (clipped).
    kept = kept.max(1.min(history.len()));
    let omitted = history.len() - kept;
    let history = &history[omitted..];
    if history.is_empty() {
        return None;
    }
    let omitted_note = if omitted > 0 {
        format!("({omitted} earlier messages omitted for length.)\n")
    } else {
        String::new()
    };
    Some(format!(
        "{intro}\n{omitted_note}<conversation>\n{}\n</conversation>\n\n{}",
        serde_json::to_string(history).unwrap_or_default(),
        prompt
    ))
}

/// Whether the provider routes this prompt as a native command: a command
/// selected in the composer leads it, or its delivered text leads with a
/// `/name` in the command grammar (Codex `command_request`, OpenCode
/// commands, Claude slash commands). Anything put in front of it would make
/// it model input. A leading path ("/tmp/app/main.rs panics…") is not a
/// command name: it is ordinary work.
fn native_command(prompt: &str, harness: HarnessId) -> bool {
    use zeron_proto::invocation::{self, Invocation};
    let selected = invocation::invocation_links(prompt)
        .into_iter()
        .next()
        .is_some_and(|(range, selection)| {
            prompt[..range.start]
                .trim_matches([' ', '\t', '\r', '\n'])
                .is_empty()
                && match selection {
                    Invocation::Command { .. } => true,
                    Invocation::Skill {
                        command: Some(command),
                        ..
                    } => command.harness == harness,
                    Invocation::Skill { .. } => false,
                }
        });
    if selected {
        return true;
    }
    let delivered = if harness == HarnessId::Codex {
        invocation::invocation_prompt(prompt)
    } else {
        invocation::harness_prompt(prompt, harness)
    };
    invocation::leading_command(&delivered)
        .is_some_and(|(name, _)| invocation::valid_skill_command_name(name))
}

/// What boot recovery does with a turn the engine cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pickup {
    /// Re-dispatched.
    Resume,
    /// Parked on a question nobody answered: the answer is the user's to give.
    AwaitingAnswer,
    /// Revived too many times in a row (a crash loop must not spend forever).
    Exhausted,
    /// Stale, a native command, already finished, or nothing to send.
    Skip,
}

/// What the journal shows of a chat's last turn.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TurnTail {
    /// The provider worked on the turn: it streamed output, or confirmed a
    /// steered prompt.
    reached_provider: bool,
    /// It asked a question that was never answered.
    awaiting_input: bool,
    /// Nothing of the parent turn at all, only subagent traffic after the
    /// last `Done`: that turn had finished.
    finished: bool,
}

/// [`TurnTail`] from a chat's journal events, newest first, read back to the
/// turn before (the previous `Done`). `closed`: the journal ends with the
/// turn's own `Done` (a graceful shutdown closed it), which is skipped.
fn turn_tail(events: impl Iterator<Item = AgentEvent>, closed: bool) -> TurnTail {
    let mut tail = TurnTail {
        finished: true,
        ..TurnTail::default()
    };
    let mut answered = std::collections::HashSet::new();
    for (ix, event) in events.enumerate() {
        match event {
            AgentEvent::Done { .. } if ix == 0 && closed => continue,
            AgentEvent::Done { .. } => break,
            AgentEvent::Subagent { .. } => continue,
            AgentEvent::InputResolved { request_id, .. } => {
                answered.insert(request_id);
            }
            AgentEvent::InputRequested { request_id, .. } => {
                tail.reached_provider = true;
                tail.awaiting_input |= !answered.contains(&request_id);
            }
            AgentEvent::TextDelta { text } | AgentEvent::ReasoningDelta { text } => {
                tail.reached_provider |= !text.trim().is_empty();
            }
            AgentEvent::ToolCall { .. }
            | AgentEvent::ToolResult { .. }
            | AgentEvent::GeneratedImage { .. }
            | AgentEvent::Visual { .. }
            | AgentEvent::AssistantMessageCompleted { .. }
            | AgentEvent::Steered { .. } => tail.reached_provider = true,
            _ => {}
        }
        tail.finished = false;
    }
    tail
}

/// Whether the transcript holds a reply to `user_id`: an assistant entry
/// after it with real content.
fn answered_in(entries: &[SessionMessageEntry], user_id: &str) -> bool {
    entries
        .iter()
        .skip_while(|entry| entry.id != user_id)
        .skip(1)
        .any(|entry| {
            entry.role == MessageRole::Assistant
                && entry.parts.iter().any(|part| match part {
                    MessagePart::Text { text, .. } | MessagePart::Reasoning { text, .. } => {
                        !text.trim().is_empty()
                    }
                    MessagePart::Tool { .. } | MessagePart::Input { .. } => true,
                    _ => false,
                })
        })
}

/// What a revived run sends a provider session that already holds the
/// interrupted turn: a nudge to carry on, not a bare repeat of the request
/// (read twice, it looks like new work, and finished side effects get
/// redone). The request still rides along, for reference: the session that
/// receives this is not always the one that holds the turn — a provider can
/// lose a turn it never checkpointed, or quietly start a new session when
/// its resume fails — and without it that session would get only the nudge.
fn revival_prompt(original: &str) -> String {
    format!(
        "Your previous turn was cut off before it finished (Zeron restarted). Continue \
         where you left off. Anything you already completed, such as edits, commands or \
         commits, is done: check before repeating it. The request is below for \
         reference; if it is not in your history yet, handle it now.\n\n\
         <request>\n{original}\n</request>"
    )
}

/// The note a turn the engine's own shutdown cut off ends with.
const SHUTDOWN_NOTE: &str = "Run interrupted by engine shutdown";

/// The note a reply opens with when the provider no longer had the session
/// the run asked to resume.
const FRESH_START_NOTICE: &str = "The provider no longer has this chat's earlier session, \
                                  so this reply starts a new one";

/// Backoff before each retry of a transient start failure.
const SPAWN_RETRY_DELAYS: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(250),
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(3),
];

/// Whether a run's start failure is plausibly transient: the OS refused the
/// spawn for a moment (antivirus holding a freshly updated CLI on Windows,
/// `ETXTBSY` while an update rewrites it, a busy or interrupted call).
/// Deterministic failures — not installed, not signed in, protocol errors —
/// surface at once. A refused permission is both: a CLI without its execute
/// bit fails that way forever, so it counts only when the harness's CLI was
/// rewritten moments ago (`cli_just_replaced`, see
/// [`cli_replaced_recently`]).
fn transient_start_failure(err: &zeron_harness::HarnessError, cli_just_replaced: bool) -> bool {
    use std::io::ErrorKind;
    let zeron_harness::HarnessError::Io(err) = err else {
        return false;
    };
    match err.kind() {
        ErrorKind::PermissionDenied => cli_just_replaced,
        ErrorKind::ResourceBusy
        | ErrorKind::ExecutableFileBusy
        | ErrorKind::WouldBlock
        | ErrorKind::Interrupted => true,
        // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION have no kind of their own.
        _ => cfg!(windows) && matches!(err.raw_os_error(), Some(32 | 33)),
    }
}

/// How recently a harness's CLI must have been rewritten for a refused
/// spawn to be read as the update still settling.
const CLI_REPLACED_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether `harness`'s CLI was modified within [`CLI_REPLACED_WINDOW`] (an
/// update, by its own updater or the engine's, that the OS or antivirus is
/// still holding). A harness without a CLI, or one that can't be read,
/// never was.
fn cli_replaced_recently(harness: &dyn Harness) -> bool {
    harness
        .executable_path()
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < CLI_REPLACED_WINDOW)
}

/// Whether a failed start says the provider no longer has the session it
/// was asked to resume (Claude: "No conversation found with session ID").
/// Deliberately narrow: reading an ordinary startup failure this way starts
/// a good conversation over (user incident 2026-08-13).
fn resume_rejected(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "no conversation found",
        "conversation not found",
        "session not found",
        "thread not found",
        "failed to setup trajectory",
        "failed to load/create db trajectory",
        "donech for checkpoint",
        "file is not a database",
        "database disk image is malformed",
    ]
    .iter()
    .any(|phrase| error.contains(phrase))
}

/// A turn is in flight: streaming, or parked on a question it is still owed an
/// answer to. Notably NOT a persistent session that has parked between turns —
/// that holds a warm child with nothing outstanding — even while background
/// subagents keep its dot Working.
fn is_active(session: &Session) -> bool {
    matches!(
        session.status,
        SessionStatus::Working | SessionStatus::AwaitingInput
    ) && !session.held_by_subagents
}

/// How often a live run (and the activity projection) checks whether a
/// session row is due its heartbeat. A check costs a lock and a compare;
/// only a due one writes. Bounds a quiet row's restamps to
/// `SESSION_HEARTBEAT_MS` plus this.
const HEARTBEAT_CHECK: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether a liveness touch should restamp (and so store) `session` at
/// `now`: only a row readers would expire, once its last stamp is a
/// heartbeat old.
fn touch_due(session: &Session, now: chrono::DateTime<Utc>) -> bool {
    zeron_proto::view::session_expires(session)
        && now.signed_duration_since(session.updated_at).num_milliseconds()
            >= zeron_proto::view::SESSION_HEARTBEAT_MS
}

// ── subagent docs ───────────────────────────────────────────────────────────

/// The per-subagent doc id: `{chatId}--sub--{suffix}`. Constrained by the
/// edge's `ID_RE` (`^[A-Za-z0-9_-]{1,128}$` — the same id names the ChatRoom
/// `chat2/{id}/ws` and the frozen blob `blob/{chatId}/{id}`): a clean, short
/// tool-use id rides verbatim; anything unclean or over budget hashes.
pub(crate) fn subagent_doc_id(chat_id: &str, tool_use_id: &str) -> String {
    let clean = tool_use_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let budget = 128usize.saturating_sub(chat_id.len() + "--sub--".len());
    if clean && !tool_use_id.is_empty() && tool_use_id.len() <= budget {
        return format!("{chat_id}--sub--{tool_use_id}");
    }
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(tool_use_id.as_bytes());
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    format!("{chat_id}--sub--{hex}")
}

/// Spawn gate: whether tagged traffic for `id` gets a subagent doc, and with
/// it a unit on the badge. A spawn chip of THIS chat does, one this run
/// folded or one already in the doc, and so does a spawn chip in a live
/// subagent's transcript: Claude tags the agents a subagent starts with their
/// own call ids, and the roster lists those nested runs under their parent
/// (`agent_tree`), so the badge counts them too. Traffic for any other id
/// stays in the run journal (#999).
fn is_chat_spawn(
    id: &str,
    folded: &[MessagePart],
    doc: &SessionDoc,
    sinks: &std::collections::HashMap<String, SubagentSink>,
) -> bool {
    let spawn_in = |parts: &[MessagePart]| {
        parts.iter().any(|p| {
            matches!(p, MessagePart::Tool { id: part, call, .. }
                if part == id && call.is_subagent_spawn())
        })
    };
    spawn_in(folded)
        || doc.has_subagent_spawn(id)
        || sinks
            .values()
            .any(|sink| spawn_in(&sink.folded) || sink.doc.has_subagent_spawn(id))
}

/// When to commit what just changed: at once, unless a commit went out less than a
/// window ago, then a window after it. The same at most one per window as waiting a
/// window every time, without making the first change after a pause wait.
fn next_commit(last: Option<tokio::time::Instant>) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    match last {
        Some(at) => (at + std::time::Duration::from_millis(STREAM_COMMIT_MS)).max(now),
        None => now,
    }
}

/// Test-only instrumentation: how often `drive_run`'s coalesced commit branch
/// fires. The sink-dirty regression test proves the branch ticks once per
/// commit window instead of spinning on a deadline left in the past.
/// Thread-local so parallel tests' runs can't bleed into the count: the
/// test's current-thread runtime runs its spawned `drive_run` on its own
/// thread.
#[cfg(test)]
thread_local! {
    static FLUSH_TICKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Host-only unrendered segment retained while a CLI grant is live so
/// ordinary shell commands in earlier parent turns or pre-steer subagent
/// segments are revealed (or redacted if suppressed) once the grant drops.
struct WithheldSegment {
    entry_index: usize,
    written: Vec<MessagePart>,
    folded: Vec<MessagePart>,
}

fn parts_have_unresolved_execs(parts: &[MessagePart]) -> bool {
    parts.iter().any(|p| {
        matches!(
            p,
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Exec { .. },
                privacy_suppressed: false,
                ..
            }
        )
    })
}

/// A live subagent transcript sink: its own doc (opened by id — the room
/// `chat2/{docId}/ws` dials automatically, so viewers sync it like a chat),
/// one streaming assistant entry folded from the tagged events. The held
/// doc Arc pins the doc warm for the LRU while the subagent runs.
struct SubagentSink {
    doc_id: String,
    doc: crate::doc_host::DocWriter,
    entry_id: String,
    started_at: i64,
    entry_index: Option<usize>,
    written: Vec<MessagePart>,
    folded: Vec<MessagePart>,
    /// Prior segments closed by parent→subagent steers (`push_user`) while a
    /// CLI grant was live, retained host-only so ordinary commands can be
    /// revealed (or redacted if suppressed) once the grant drops.
    withheld_segments: Vec<WithheldSegment>,
    dirty: bool,
}

impl SubagentSink {
    fn flush(&mut self, device_id: &str, withhold_unresolved_execs: bool) {
        if !self.dirty {
            return;
        }
        // An empty fold still counts as flushed: leaving dirty set would hold
        // the run loop's coalesced-commit guard open on a deadline already in
        // the past, spinning it until the subagent emits real content.
        self.dirty = false;
        if self.folded.is_empty() {
            return;
        }
        let rendered = render_parts_with_policy(&self.folded, withhold_unresolved_execs);
        let result = match self.entry_index {
            Some(ix) => {
                let mut w = SegmentWriter::resume(&self.doc, ix, std::mem::take(&mut self.written));
                let r = w.sync(&rendered);
                let (ix, written) = w.into_state();
                self.entry_index = Some(ix);
                self.written = written;
                r
            }
            None => {
                match SegmentWriter::begin(&self.doc, &self.entry_id, device_id, self.started_at) {
                    Ok(mut w) => {
                        let r = w.sync(&rendered);
                        let (ix, written) = w.into_state();
                        self.entry_index = Some(ix);
                        self.written = written;
                        r
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(err) = result {
            // Fail soft: a broken subagent doc degrades to chip-only, never
            // errors the chat.
            tracing::warn!(doc = %self.doc_id, error = %err, "subagent sink flush failed");
        }
    }

    /// A parent→subagent steer ([`AgentEvent::UserMessage`], tagged): close
    /// the open assistant segment (it reads Complete above the steer), write
    /// the steer as its own USER entry, and reset so the next tagged delta
    /// opens a fresh assistant entry below it — the subagent transcript then
    /// reads like any steered chat.
    fn push_user(
        &mut self,
        device_id: &str,
        text: &str,
        id: Option<String>,
        status: MessageStatus,
        withhold_unresolved_execs: bool,
    ) {
        let rendered = render_parts_with_policy(&self.folded, withhold_unresolved_execs);
        let closed = match self.entry_index.take() {
            Some(ix) => SegmentWriter::resume(&self.doc, ix, std::mem::take(&mut self.written))
                .finish_returning_state(&rendered, MessageStatus::Complete)
                .map(Some),
            None if !self.folded.is_empty() => {
                match SegmentWriter::begin(&self.doc, &self.entry_id, device_id, self.started_at) {
                    Ok(w) => w
                        .finish_returning_state(&rendered, MessageStatus::Complete)
                        .map(Some),
                    Err(e) => Err(e),
                }
            }
            None => Ok(None),
        };
        match closed {
            Ok(Some((entry_index, written)))
                if withhold_unresolved_execs && parts_have_unresolved_execs(&self.folded) =>
            {
                self.withheld_segments.push(WithheldSegment {
                    entry_index,
                    written,
                    folded: std::mem::take(&mut self.folded),
                });
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(doc = %self.doc_id, error = %err, "subagent segment close failed");
            }
        }
        let entry = SessionMessageEntry {
            id: id.unwrap_or_else(new_id),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.to_owned(),
            }],
            created_at: now_ms(),
            device_id: device_id.to_owned(),
            status: Some(status),
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        };
        if let Err(err) = self.doc.push_message(&entry) {
            tracing::warn!(doc = %self.doc_id, error = %err, "subagent steer write failed");
        }
        self.entry_id = new_id();
        self.started_at = now_ms();
        self.written = Vec::new();
        self.folded = Vec::new();
        self.dirty = false;
    }

    /// True if this subagent has any non-suppressed `ToolCall::Exec` in its
    /// withheld pre-steer segments, live fold, or persisted doc entries whose
    /// origin is still unresolved while the run's CLI grant remains live.
    fn has_unresolved_execs(&self) -> bool {
        if !self.withheld_segments.is_empty() || parts_have_unresolved_execs(&self.folded) {
            return true;
        }
        self.doc
            .read_entries()
            .map(|entries| entries.iter().any(|e| parts_have_unresolved_execs(&e.parts)))
            .unwrap_or(false)
    }

    /// Flush withheld state into the live subagent `SessionDoc` and return a
    /// withheld JSON snapshot for initial R2 publication while keeping the
    /// sink open for final reveal/redaction once the CLI grant drops.
    fn flush_withheld_snapshot(&mut self, device_id: &str, status: MessageStatus) -> Option<String> {
        self.dirty = true;
        self.flush(device_id, true);
        let mut entries = zeron_doc::join_continuation_entries(self.doc.read_entries().ok()?);
        for entry in &mut entries {
            entry.parts = render_parts_with_policy(&entry.parts, true);
        }
        if let Some(last) = entries.last_mut() {
            last.status = Some(status);
        }
        serde_json::to_string(&entries).ok()
    }

    /// Final flush + entry finalize; returns the transcript JSON for the
    /// frozen blob (entries as the client renders them). When
    /// `withhold_unresolved_execs` is true, sensitive fields on unresolved
    /// `Exec` parts are withheld from BOTH the doc write and the returned JSON.
    /// When `false`, any pre-steer withheld segments are revealed in place
    /// BEFORE reading the final doc entries so ordinary commands never stay
    /// stuck as `"running…"`.
    fn finish(
        mut self,
        device_id: &str,
        status: MessageStatus,
        withhold_unresolved_execs: bool,
    ) -> Option<String> {
        if !withhold_unresolved_execs {
            for seg in self.withheld_segments.drain(..) {
                let rendered = render_parts(&seg.folded);
                if let Err(err) =
                    SegmentWriter::resume(&self.doc, seg.entry_index, seg.written).sync(&rendered)
                {
                    tracing::warn!(
                        doc = %self.doc_id,
                        error = %err,
                        "subagent withheld segment reveal failed"
                    );
                }
            }
        }
        let rendered = render_parts_with_policy(&self.folded, withhold_unresolved_execs);
        let finished = match self.entry_index {
            Some(ix) => SegmentWriter::resume(&self.doc, ix, std::mem::take(&mut self.written))
                .finish(&rendered, status),
            None if !self.folded.is_empty() => {
                match SegmentWriter::begin(&self.doc, &self.entry_id, device_id, self.started_at) {
                    Ok(w) => w.finish(&rendered, status),
                    Err(e) => Err(e),
                }
            }
            None => Ok(()),
        };
        if let Err(err) = finished {
            tracing::warn!(doc = %self.doc_id, error = %err, "subagent sink finish failed");
        }
        let mut entries = zeron_doc::join_continuation_entries(self.doc.read_entries().ok()?);
        if withhold_unresolved_execs {
            for entry in &mut entries {
                entry.parts = render_parts_with_policy(&entry.parts, true);
            }
        }
        serde_json::to_string(&entries).ok()
    }
}

/// What a parked turn settles to: Working while any subagent is still
/// live (a background agent is still running for this chat), else Idle.
fn parked_status(subagents: &std::collections::HashSet<String>) -> SessionStatus {
    if subagents.is_empty() {
        SessionStatus::Idle
    } else {
        SessionStatus::Working
    }
}

fn stamp_subagent_chip(
    doc: &SessionDoc,
    sinks: &mut std::collections::HashMap<String, SubagentSink>,
    owners: &mut std::collections::HashMap<String, String>,
    host: Option<&DocHost>,
    id: &str,
    subagent_ref: Option<&str>,
    status: &str,
) -> bool {
    if let Ok(true) = doc.update_subagent_chip(id, subagent_ref, Some(status), None) {
        return true;
    }
    let parsed =
        serde_json::from_value::<zeron_doc::SubagentStatus>(serde_json::json!(status)).ok();
    for sink in sinks.values_mut() {
        let folded = sink.folded.iter_mut().find_map(|p| match p {
            MessagePart::Tool {
                id: part,
                call,
                subagent_ref,
                subagent_status,
                ..
            } if part == id && call.is_subagent_spawn() => Some((subagent_ref, subagent_status)),
            _ => None,
        });
        let found = match folded {
            Some((chip_ref, chip_status)) => {
                if let Some(r) = subagent_ref {
                    *chip_ref = Some(r.to_owned());
                }
                *chip_status = parsed;
                sink.dirty = true;
                true
            }
            None => matches!(
                sink.doc
                    .update_subagent_chip(id, subagent_ref, Some(status), None),
                Ok(true)
            ),
        };
        if found {
            owners.insert(id.to_owned(), sink.doc_id.clone());
            return true;
        }
    }
    owners
        .get(id)
        .and_then(|owner| host?.open(owner).ok())
        .is_some_and(|handle| {
            matches!(
                handle
                    .writer()
                    .update_subagent_chip(id, subagent_ref, Some(status), None),
                Ok(true)
            )
        })
}

/// A finished subagent whose final reveal/R2 freeze is deferred until the
/// run's CLI grant is revoked, so unresolved `Exec` fields are never
/// published or frozen before run-level CLI provenance is decided.
struct PendingSubagentFreeze {
    parent_tool_use_id: String,
    sink: SubagentSink,
    status: MessageStatus,
}

/// The parent-chip refresh a tagged event implies, for the in-place (parked)
/// path — LIFECYCLE ONLY, mirroring the fold (live tails were rejected:
/// per-delta chip rewrites grew the parent doc for the whole run).
fn subagent_chip_update(event: &AgentEvent) -> Option<&'static str> {
    match event {
        AgentEvent::Done { status, .. } => Some(match status {
            DoneStatus::Errored => "failed",
            DoneStatus::Interrupted => "stopped",
            DoneStatus::Completed => "done",
        }),
        _ => Some("running"),
    }
}

/// Auto asked of an agent with no auto mode and no stricter mode to fall
/// back to (Cursor, Pi: they ignore the access mode, so they'd run it with
/// full access). Refused before launch, whatever the client sent.
fn auto_unavailable(
    request: &RunRequest,
    offered: &[zeron_proto::AccessMode],
) -> Option<zeron_harness::HarnessError> {
    (!request.auto_approve && request.access.honored_by(offered).is_none()).then(|| {
        zeron_harness::HarnessError::Protocol(
            "This agent can't run in Auto. Choose another access mode or agent.".into(),
        )
    })
}

/// A reviewer's words as the doc keeps them: their first `max` characters.
fn cap_review_text(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

/// Stamp the host-minted unique `execution_key` onto the newest folded
/// `MessagePart::Tool` matching `tool_id`.
fn stamp_execution_key(parts: &mut [MessagePart], tool_id: &str, key: &str) {
    for part in parts.iter_mut().rev() {
        if let MessagePart::Tool {
            id,
            execution_key,
            ..
        } = part
            && id == tool_id
        {
            if execution_key.is_none() {
                *execution_key = Some(key.to_owned());
            }
            break;
        }
    }
}

/// One tracked `Exec` execution within a run/turn, uniquely identified by its
/// host-minted `execution_key` alongside the document (`doc_id`) and provider-
/// local `tool_id` it belongs to.
#[derive(Debug, Clone)]
struct TrackedExecRef {
    doc_id: String,
    tool_id: String,
    execution_key: String,
    is_subagent: bool,
}

#[derive(Debug, Clone)]
struct OpenExec {
    doc_id: String,
    tool_id: String,
}

/// Outcome of observing newly drained CLI dispatches: whether current in-memory
/// folds mutated, plus any already-committed `(doc_id, execution_key, is_subagent)`
/// parts from earlier turns/subagents whose persisted documents must be redacted.
#[derive(Debug, Default)]
struct DispatchObservation {
    mutated_current: bool,
    redact_committed: Vec<(String, String, bool)>,
}

/// Tracks shell `Exec` executions within a run/turn:
/// - Mints a unique host `execution_key` per `(doc_id, tool_id)` lifecycle so
///   document parts, journal exchanges, and persisted decisions never collide
///   across subagents or reused provider-local IDs.
/// - Enforces host-authenticated per-execution provenance bound strictly to
///   `(exec_doc_id, execution_key)` — never raw provider-local tool IDs.
/// - Fails closed by suppressing ALL plausible executions (including updating
///   already-committed prior-turn/subagent documents) whenever an unattributed
///   run-level CLI dispatch arrives or per-grant dispatch overflow loses
///   attribution evidence.
/// - Persists only decision state transitions, batched into one file write.
#[derive(Default)]
struct ExecCliCorrelator {
    /// Root run grant identifier for this run (`None` for runs without a grant
    /// or synthetic unit-test dispatches with `grant_id: None`).
    grant_id: Option<u64>,
    /// Active `(doc_id, tool_id) -> execution_key` for open tool calls.
    active_keys: HashMap<(String, String), String>,
    /// Most recent `(doc_id, tool_id) -> execution_key` for duplicate result echoes.
    last_keys: HashMap<(String, String), String>,
    /// Open `Exec`s keyed by `execution_key`.
    open_execs: HashMap<String, OpenExec>,
    /// All `Exec`s (parent + subagent) observed in the current turn.
    turn_execs: Vec<TrackedExecRef>,
    /// Non-suppressed `Exec`s committed in earlier turns/subagents of this run
    /// (retained so delayed background CLI dispatches redact persisted docs too).
    committed_execs: Vec<TrackedExecRef>,
    /// Host-authenticated per-execution dispatches keyed strictly by
    /// `(doc_id, execution_key)` (never raw provider-local tool ID).
    authenticated_dispatches: HashMap<(String, String), Vec<zeron_mcp::AuthenticatedToolDispatch>>,
    /// Pre-open authenticated dispatches keyed strictly by
    /// `(grant_id, doc_id, execution_key)` (arrived before the harness
    /// delivered `AgentEvent::ToolCall`). Preserved across parent turn
    /// boundaries until matched by their `ToolCall` or the run grant retires.
    pending_authenticated:
        HashMap<(Option<u64>, String, String), Vec<zeron_mcp::AuthenticatedToolDispatch>>,
    /// Execution keys whose privacy suppression / output refusal is finalized.
    suppressed_keys: std::collections::HashSet<String>,
    /// Last decision durably persisted to disk per `execution_key` (state-
    /// transition deduplication so repeated dispatches never amplify disk I/O).
    persisted_decisions: HashMap<String, crate::run_journal::ToolOutputDecision>,
    /// Execution keys across this run whose `ToolResult` arrived while the CLI
    /// grant is still live; kept pending (never `Allowed`) until grant
    /// revocation and final dispatch drain at [`Self::finalize_run`].
    pending_release_keys: Vec<String>,
    /// True once an unattributed run-level CLI dispatch or dispatch overflow
    /// was observed in this turn.
    ambiguous_cli_observed: bool,
}

impl ExecCliCorrelator {
    fn for_grant(grant_id: Option<u64>) -> Self {
        Self {
            grant_id,
            ..Self::default()
        }
    }
    /// Resolve or mint the host `execution_key` for `event` (unwrapping any
    /// `AgentEvent::Subagent` envelopes to scope keys by exact subagent doc).
    fn key_for_event(&mut self, root_chat_id: &str, event: &AgentEvent) -> Option<String> {
        let mut scope_doc = root_chat_id.to_owned();
        let mut inner = event;
        while let AgentEvent::Subagent {
            parent_tool_use_id,
            event: child,
        } = inner
        {
            scope_doc = subagent_doc_id(&scope_doc, parent_tool_use_id);
            inner = child;
        }
        match inner {
            AgentEvent::ToolCall { id, .. } if id != zeron_proto::LIVE_PLAN_TOOL_ID => {
                let pair = (scope_doc, id.clone());
                if let Some(existing) = self.active_keys.get(&pair) {
                    return Some(existing.clone());
                }
                let key = new_id();
                self.active_keys.insert(pair.clone(), key.clone());
                self.last_keys.insert(pair, key.clone());
                Some(key)
            }
            AgentEvent::ToolResult { id, .. } if id != zeron_proto::LIVE_PLAN_TOOL_ID => {
                let pair = (scope_doc, id.clone());
                self.active_keys
                    .remove(&pair)
                    .or_else(|| self.last_keys.get(&pair).cloned())
            }
            _ => None,
        }
    }

    fn is_open_exec(&self, doc_id: &str, tool_id: &str) -> bool {
        self.open_execs
            .values()
            .any(|e| e.doc_id == doc_id && e.tool_id == tool_id)
    }

    fn key_for_exec(&self, doc_id: &str, tool_id: &str) -> Option<String> {
        self.turn_execs
            .iter()
            .rev()
            .find(|r| r.doc_id == doc_id && r.tool_id == tool_id)
            .map(|r| r.execution_key.clone())
            .or_else(|| self.last_keys.get(&(doc_id.to_owned(), tool_id.to_owned())).cloned())
    }

    fn record_turn_exec(&mut self, entry: TrackedExecRef) {
        if !self
            .turn_execs
            .iter()
            .any(|existing| existing.execution_key == entry.execution_key)
        {
            self.turn_execs.push(entry);
        }
    }

    fn queue_decision(
        &self,
        pending: &mut Vec<(String, crate::run_journal::ToolOutputDecision)>,
        execution_key: &str,
        decision: crate::run_journal::ToolOutputDecision,
    ) {
        if self.persisted_decisions.get(execution_key)
            == Some(&crate::run_journal::ToolOutputDecision::Suppressed)
        {
            return;
        }
        if self.persisted_decisions.get(execution_key) == Some(&decision) {
            return;
        }
        if let Some(existing) = pending.iter_mut().find(|(k, _)| k == execution_key) {
            if decision == crate::run_journal::ToolOutputDecision::Suppressed {
                existing.1 = decision;
            }
            return;
        }
        pending.push((execution_key.to_owned(), decision));
    }

    fn commit_decisions(
        &mut self,
        journal: &RunJournal,
        chat_id: &str,
        pending: Vec<(String, crate::run_journal::ToolOutputDecision)>,
    ) {
        if pending.is_empty() {
            return;
        }
        let batch: Vec<(&str, crate::run_journal::ToolOutputDecision)> = pending
            .iter()
            .map(|(k, d)| (k.as_str(), *d))
            .collect();
        if journal.record_tool_output_decisions(chat_id, &batch).is_ok() {
            for (k, d) in pending {
                self.persisted_decisions.insert(k, d);
            }
        }
    }

    fn suppress_in_folds(
        &mut self,
        doc_id: &str,
        tool_id: &str,
        execution_key: &str,
        chat_id: &str,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        pending_decisions: &mut Vec<(String, crate::run_journal::ToolOutputDecision)>,
    ) -> bool {
        self.suppressed_keys.insert(execution_key.to_owned());
        self.authenticated_dispatches
            .remove(&(doc_id.to_owned(), execution_key.to_owned()));
        self.queue_decision(
            pending_decisions,
            execution_key,
            crate::run_journal::ToolOutputDecision::Suppressed,
        );
        if doc_id == chat_id {
            apply_authenticated_dispatches(folded, Some(tool_id), Some(execution_key), &[], true)
        } else {
            let mut mutated = false;
            for (sub_doc_id, sub_folded, sub_dirty) in subagent_folds.iter_mut() {
                if *sub_doc_id == doc_id
                    && apply_authenticated_dispatches(
                        sub_folded,
                        Some(tool_id),
                        Some(execution_key),
                        &[],
                        true,
                    )
                {
                    **sub_dirty = true;
                    mutated = true;
                }
            }
            mutated
        }
    }

    fn suppress_all_plausible(
        &mut self,
        chat_id: &str,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        pending_decisions: &mut Vec<(String, crate::run_journal::ToolOutputDecision)>,
        out: &mut DispatchObservation,
    ) {
        self.ambiguous_cli_observed = true;
        let plausible_turn: Vec<TrackedExecRef> = self.turn_execs.clone();
        for tracked in plausible_turn {
            if self.suppress_in_folds(
                &tracked.doc_id,
                &tracked.tool_id,
                &tracked.execution_key,
                chat_id,
                folded,
                subagent_folds,
                pending_decisions,
            ) {
                out.mutated_current = true;
            }
        }
        let committed: Vec<TrackedExecRef> = self.committed_execs.clone();
        for tracked in committed {
            if tracked.is_subagent {
                for (sub_doc_id, sub_folded, sub_dirty) in subagent_folds.iter_mut() {
                    if *sub_doc_id == tracked.doc_id
                        && apply_authenticated_dispatches(
                            sub_folded,
                            Some(&tracked.tool_id),
                            Some(&tracked.execution_key),
                            &[],
                            true,
                        )
                    {
                        **sub_dirty = true;
                        out.mutated_current = true;
                    }
                }
            }
            if self.suppressed_keys.insert(tracked.execution_key.clone()) {
                self.queue_decision(
                    pending_decisions,
                    &tracked.execution_key,
                    crate::run_journal::ToolOutputDecision::Suppressed,
                );
                out.redact_committed.push((
                    tracked.doc_id,
                    tracked.execution_key,
                    tracked.is_subagent,
                ));
            }
        }
    }

    /// Defense-in-depth: apply any finalized suppression keys (preserving exact
    /// host-authenticated MCP attribution when provenance was unambiguous) onto
    /// `parts` before revealing withheld parent or subagent segments at run
    /// teardown.
    fn redact_suppressed_parts(&self, doc_id: &str, parts: &mut [MessagePart]) {
        for key in &self.suppressed_keys {
            if !self.ambiguous_cli_observed
                && let Some(list) = self
                    .authenticated_dispatches
                    .get(&(doc_id.to_owned(), key.clone()))
            {
                apply_authenticated_dispatches(parts, None, Some(key), list, false);
            } else {
                apply_authenticated_dispatches(parts, None, Some(key), &[], true);
            }
        }
    }

    /// Observe newly drained authenticated CLI dispatches. Never discards
    /// pre-open dispatches, never guesses a definitive `ToolCall::Mcp` onto an
    /// unattributed execution, fails closed on dispatch overflow or any
    /// unattributed run-level dispatch, batches all decision writes, and returns
    /// any earlier committed `(doc_id, execution_key, is_subagent)` parts that
    /// must be redacted in place in their persisted `SessionDoc`s.
    fn observe_dispatches(
        &mut self,
        drained: DrainedCliDispatches,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        let mut out = DispatchObservation::default();
        if drained.is_empty() {
            return out;
        }
        let mut pending_decisions = Vec::new();
        for observed in drained.dispatches {
            let dispatch = observed.dispatch;
            if let (Some(target_doc), Some(target_key)) = (
                dispatch.exec_doc_id.clone(),
                dispatch.execution_key.clone(),
            ) {
                // Host-authenticated per-execution provenance bound strictly to
                // `(exec_doc_id, execution_key)` — never raw provider-local IDs.
                let matched_in_folded = target_doc == chat_id
                    && folded.iter().any(|p| {
                        matches!(
                            p,
                            MessagePart::Tool { execution_key: Some(k), .. } if k == &target_key
                        )
                    });
                let matched_in_sub = target_doc != chat_id
                    && subagent_folds.iter().any(|(sub_doc, sub, _)| {
                        *sub_doc == target_doc
                            && sub.iter().any(|p| {
                                matches!(
                                    p,
                                    MessagePart::Tool { execution_key: Some(k), .. }
                                        if k == &target_key
                                )
                            })
                    });
                let target_pair = (target_doc.clone(), target_key.clone());
                if matched_in_folded || matched_in_sub {
                    self.suppressed_keys.insert(target_key.clone());
                    self.queue_decision(
                        &mut pending_decisions,
                        &target_key,
                        crate::run_journal::ToolOutputDecision::Suppressed,
                    );
                    let entry = self
                        .authenticated_dispatches
                        .entry(target_pair)
                        .or_default();
                    entry.push(dispatch);
                    if matched_in_folded
                        && !self.ambiguous_cli_observed
                        && apply_authenticated_dispatches(
                            folded,
                            None,
                            Some(&target_key),
                            entry,
                            false,
                        )
                    {
                        out.mutated_current = true;
                    }
                    if matched_in_sub && !self.ambiguous_cli_observed {
                        for (sub_doc, sub_folded, sub_dirty) in subagent_folds.iter_mut() {
                            if *sub_doc == target_doc
                                && apply_authenticated_dispatches(
                                    sub_folded,
                                    None,
                                    Some(&target_key),
                                    entry,
                                    false,
                                )
                            {
                                **sub_dirty = true;
                                out.mutated_current = true;
                            }
                        }
                    }
                } else {
                    let committed_matches: Vec<TrackedExecRef> = self
                        .committed_execs
                        .iter()
                        .filter(|tracked| {
                            tracked.doc_id == target_doc && tracked.execution_key == target_key
                        })
                        .cloned()
                        .collect();
                    if !committed_matches.is_empty() {
                        if !self.ambiguous_cli_observed {
                            self.authenticated_dispatches
                                .entry(target_pair.clone())
                                .or_default()
                                .push(dispatch);
                        }
                        for tracked in committed_matches {
                            if tracked.is_subagent {
                                for (sub_doc_id, sub_folded, sub_dirty) in subagent_folds.iter_mut()
                                {
                                    if *sub_doc_id == tracked.doc_id
                                        && apply_authenticated_dispatches(
                                            sub_folded,
                                            Some(&tracked.tool_id),
                                            Some(&tracked.execution_key),
                                            &[],
                                            true,
                                        )
                                    {
                                        **sub_dirty = true;
                                        out.mutated_current = true;
                                    }
                                }
                            }
                            if self.suppressed_keys.insert(tracked.execution_key.clone()) {
                                self.queue_decision(
                                    &mut pending_decisions,
                                    &tracked.execution_key,
                                    crate::run_journal::ToolOutputDecision::Suppressed,
                                );
                                out.redact_committed.push((
                                    tracked.doc_id,
                                    tracked.execution_key,
                                    tracked.is_subagent,
                                ));
                            }
                        }
                    } else {
                        // Pre-open host-authenticated dispatch: buffer strictly by
                        // `(grant_id, doc_id, execution_key)` until its `ToolCall`
                        // arrives or the run grant is retired.
                        self.pending_authenticated
                            .entry((dispatch.grant_id, target_doc, target_key))
                            .or_default()
                            .push(dispatch);
                    }
                }
            } else {
                // Unattributed run-level CLI dispatch: without host binding to
                // one specific execution, fail closed across ALL plausible
                // executions in the current turn AND earlier committed turns /
                // subagents (an earlier opaque execution could have a live
                // background descendant even while a recognized command is open).
                self.suppress_all_plausible(
                    chat_id,
                    folded,
                    subagent_folds,
                    &mut pending_decisions,
                    &mut out,
                );
            }
        }
        if drained.overflowed {
            // Dispatch buffer overflow lost attribution evidence: fail closed
            // across all plausible executions.
            self.suppress_all_plausible(
                chat_id,
                folded,
                subagent_folds,
                &mut pending_decisions,
                &mut out,
            );
        }
        self.commit_decisions(journal, chat_id, pending_decisions);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn on_exec_open(
        &mut self,
        doc_id: &str,
        id: &str,
        execution_key: &str,
        command: &str,
        dispatches: DrainedCliDispatches,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        let is_recognized_cli = zeron_proto::delegation::contains_zeron_cli_invocation(command);
        self.open_execs.insert(
            execution_key.to_owned(),
            OpenExec {
                doc_id: doc_id.to_owned(),
                tool_id: id.to_owned(),
            },
        );
        self.record_turn_exec(TrackedExecRef {
            doc_id: doc_id.to_owned(),
            tool_id: id.to_owned(),
            execution_key: execution_key.to_owned(),
            is_subagent: doc_id != chat_id,
        });
        let mut out = self.observe_dispatches(dispatches, folded, subagent_folds, journal, chat_id);
        let mut pending_decisions = Vec::new();
        if is_recognized_cli {
            self.suppressed_keys.insert(execution_key.to_owned());
            self.queue_decision(
                &mut pending_decisions,
                execution_key,
                crate::run_journal::ToolOutputDecision::Suppressed,
            );
        }
        let target_pair = (doc_id.to_owned(), execution_key.to_owned());
        if let Some(pending) =
            self.pending_authenticated
                .remove(&(self.grant_id, doc_id.to_owned(), execution_key.to_owned()))
        {
            self.suppressed_keys.insert(execution_key.to_owned());
            self.queue_decision(
                &mut pending_decisions,
                execution_key,
                crate::run_journal::ToolOutputDecision::Suppressed,
            );
            let entry = self
                .authenticated_dispatches
                .entry(target_pair)
                .or_default();
            entry.extend(pending);
            if !self.ambiguous_cli_observed
                && apply_authenticated_dispatches(folded, Some(id), Some(execution_key), entry, false)
            {
                out.mutated_current = true;
            }
        }
        if self.ambiguous_cli_observed
            && self.suppress_in_folds(
                doc_id,
                id,
                execution_key,
                chat_id,
                folded,
                subagent_folds,
                &mut pending_decisions,
            )
        {
            out.mutated_current = true;
        }
        self.commit_decisions(journal, chat_id, pending_decisions);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn on_exec_close(
        &mut self,
        doc_id: &str,
        id: &str,
        execution_key: &str,
        cli_grant_active: bool,
        dispatches: DrainedCliDispatches,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        let mut out = self.observe_dispatches(dispatches, folded, subagent_folds, journal, chat_id);
        if self.open_execs.remove(execution_key).is_none() {
            return out;
        }
        let mut pending_decisions = Vec::new();
        if self.ambiguous_cli_observed || self.suppressed_keys.contains(execution_key) {
            let target_pair = (doc_id.to_owned(), execution_key.to_owned());
            if let Some(list) = self
                .authenticated_dispatches
                .get(&target_pair)
                .filter(|_| !self.ambiguous_cli_observed)
            {
                if apply_authenticated_dispatches(folded, Some(id), Some(execution_key), list, false)
                {
                    out.mutated_current = true;
                }
            } else if apply_authenticated_dispatches(
                folded,
                Some(id),
                Some(execution_key),
                &[],
                true,
            ) {
                out.mutated_current = true;
            }
            self.queue_decision(
                &mut pending_decisions,
                execution_key,
                crate::run_journal::ToolOutputDecision::Suppressed,
            );
        } else if !cli_grant_active {
            // Non-CLI run: no shell Exec holds a CLI grant, so a non-suppressed
            // Exec can record its affirmative release decision immediately.
            self.queue_decision(
                &mut pending_decisions,
                execution_key,
                crate::run_journal::ToolOutputDecision::Allowed,
            );
        } else if !self
            .pending_release_keys
            .iter()
            .any(|existing| existing == execution_key)
        {
            // CLI-enabled run: keep output-release PENDING across turn
            // boundaries until the CLI grant is revoked and final dispatches
            // are drained at `finalize_run`.
            self.pending_release_keys.push(execution_key.to_owned());
        }
        self.commit_decisions(journal, chat_id, pending_decisions);
        out
    }

    /// Observe a subagent `Exec` tool call/result so subagent commands inherit
    /// host execution-key binding, fail-closed output-release policy, and
    /// ambiguous CLI suppression.
    #[allow(clippy::too_many_arguments)]
    fn on_subagent_event(
        &mut self,
        sub_doc_id: &str,
        sub_event: &AgentEvent,
        execution_key: Option<&str>,
        cli_grant_active: bool,
        sub_folded: &mut [MessagePart],
        journal: &RunJournal,
        chat_id: &str,
    ) -> bool {
        let mut pending_decisions = Vec::new();
        let mut mutated = false;
        let mut inner_ev = sub_event;
        while let AgentEvent::Subagent { event: child, .. } = inner_ev {
            inner_ev = child;
        }
        match inner_ev {
            AgentEvent::ToolCall { id, call }
                if matches!(call, zeron_proto::ToolCall::Exec { .. })
                    && id != zeron_proto::LIVE_PLAN_TOOL_ID =>
            {
                let Some(exec_key) = execution_key else {
                    return false;
                };
                let zeron_proto::ToolCall::Exec { command } = call else {
                    unreachable!();
                };
                let is_cli = zeron_proto::delegation::contains_zeron_cli_invocation(command);
                self.open_execs.insert(
                    exec_key.to_owned(),
                    OpenExec {
                        doc_id: sub_doc_id.to_owned(),
                        tool_id: id.clone(),
                    },
                );
                self.record_turn_exec(TrackedExecRef {
                    doc_id: sub_doc_id.to_owned(),
                    tool_id: id.clone(),
                    execution_key: exec_key.to_owned(),
                    is_subagent: true,
                });
                if is_cli || self.ambiguous_cli_observed {
                    self.suppressed_keys.insert(exec_key.to_owned());
                    self.queue_decision(
                        &mut pending_decisions,
                        exec_key,
                        crate::run_journal::ToolOutputDecision::Suppressed,
                    );
                    if self.ambiguous_cli_observed {
                        mutated = apply_authenticated_dispatches(
                            sub_folded,
                            Some(id),
                            Some(exec_key),
                            &[],
                            true,
                        );
                    }
                }
                let target_pair = (sub_doc_id.to_owned(), exec_key.to_owned());
                if let Some(pending) = self.pending_authenticated.remove(&(
                    self.grant_id,
                    sub_doc_id.to_owned(),
                    exec_key.to_owned(),
                )) {
                    self.suppressed_keys.insert(exec_key.to_owned());
                    self.queue_decision(
                        &mut pending_decisions,
                        exec_key,
                        crate::run_journal::ToolOutputDecision::Suppressed,
                    );
                    let entry = self
                        .authenticated_dispatches
                        .entry(target_pair)
                        .or_default();
                    entry.extend(pending);
                    if !self.ambiguous_cli_observed
                        && apply_authenticated_dispatches(
                            sub_folded,
                            Some(id),
                            Some(exec_key),
                            entry,
                            false,
                        )
                    {
                        mutated = true;
                    }
                }
            }
            AgentEvent::ToolResult { id, .. } => {
                let Some(exec_key) = execution_key
                    .map(str::to_owned)
                    .or_else(|| self.key_for_exec(sub_doc_id, id))
                else {
                    return false;
                };
                if !self
                    .turn_execs
                    .iter()
                    .any(|existing| existing.execution_key == exec_key)
                {
                    return false;
                }
                self.open_execs.remove(&exec_key);
                if self.ambiguous_cli_observed || self.suppressed_keys.contains(&exec_key) {
                    self.queue_decision(
                        &mut pending_decisions,
                        &exec_key,
                        crate::run_journal::ToolOutputDecision::Suppressed,
                    );
                    let target_pair = (sub_doc_id.to_owned(), exec_key.clone());
                    if let Some(list) = self
                        .authenticated_dispatches
                        .get(&target_pair)
                        .filter(|_| !self.ambiguous_cli_observed)
                    {
                        mutated = apply_authenticated_dispatches(
                            sub_folded,
                            Some(id),
                            Some(&exec_key),
                            list,
                            false,
                        );
                    } else {
                        mutated = apply_authenticated_dispatches(
                            sub_folded,
                            Some(id),
                            Some(&exec_key),
                            &[],
                            true,
                        );
                    }
                } else if !cli_grant_active {
                    self.queue_decision(
                        &mut pending_decisions,
                        &exec_key,
                        crate::run_journal::ToolOutputDecision::Allowed,
                    );
                } else if !self
                    .pending_release_keys
                    .iter()
                    .any(|existing| existing == &exec_key)
                {
                    self.pending_release_keys.push(exec_key);
                }
            }
            _ => {}
        }
        self.commit_decisions(journal, chat_id, pending_decisions);
        mutated
    }

    /// Settle a parent turn boundary.
    ///
    /// When `grant_still_active` is `true`, the run's CLI grant is STILL live
    /// (parked persistent session, steer, or quiesce): any suppressed executions
    /// persist `Suppressed`, while unresolved executions STAY PENDING (never
    /// `Allowed`) and `pending_authenticated` pre-open child evidence is
    /// retained across the boundary so background subagents cannot lose
    /// buffered provenance or leak journal output before grant revocation.
    ///
    /// When `grant_still_active` is `false`, delegates directly to
    /// [`Self::finalize_run`].
    fn finalize_turn(&mut self, journal: &RunJournal, chat_id: &str, grant_still_active: bool) {
        if !grant_still_active {
            self.finalize_run(journal, chat_id);
            return;
        }
        let mut pending_decisions = Vec::new();
        let ambiguous = self.ambiguous_cli_observed;
        let mut still_pending = Vec::new();
        for key in std::mem::take(&mut self.pending_release_keys) {
            if ambiguous || self.suppressed_keys.contains(&key) {
                self.suppressed_keys.insert(key.clone());
                self.queue_decision(
                    &mut pending_decisions,
                    &key,
                    crate::run_journal::ToolOutputDecision::Suppressed,
                );
            } else {
                still_pending.push(key);
            }
        }
        self.pending_release_keys = still_pending;
        self.commit_decisions(journal, chat_id, pending_decisions);
        // Retain any background subagent Execs still running across parent turn
        // boundaries; promote all settled Execs to `committed_execs`.
        self.open_execs.retain(|_, open| open.doc_id != chat_id);
        let mut still_open_turn_execs = Vec::new();
        for tracked in self.turn_execs.drain(..) {
            if self.open_execs.contains_key(&tracked.execution_key) {
                still_open_turn_execs.push(tracked);
            } else if !self.suppressed_keys.contains(&tracked.execution_key) {
                self.committed_execs.push(tracked);
            }
        }
        self.turn_execs = still_open_turn_execs;
        // Preserve `pending_authenticated` and `authenticated_dispatches` while
        // the CLI grant remains live; reset only the per-turn ambiguity flag
        // after all prior-turn execs have been recorded in `suppressed_keys`.
        self.ambiguous_cli_observed = false;
    }

    /// Finalize ALL pending `ToolOutputDecision`s at run teardown AFTER the
    /// CLI grant has been revoked and final dispatches have been drained,
    /// committing every remaining non-suppressed execution as `Allowed` in ONE
    /// batched write and retiring all per-run buffers.
    fn finalize_run(&mut self, journal: &RunJournal, chat_id: &str) {
        let mut pending_decisions = Vec::new();
        let ambiguous = self.ambiguous_cli_observed;
        for key in std::mem::take(&mut self.pending_release_keys) {
            let decision = if ambiguous || self.suppressed_keys.contains(&key) {
                crate::run_journal::ToolOutputDecision::Suppressed
            } else {
                crate::run_journal::ToolOutputDecision::Allowed
            };
            self.queue_decision(&mut pending_decisions, &key, decision);
        }
        self.commit_decisions(journal, chat_id, pending_decisions);
        self.open_execs.clear();
        self.turn_execs.clear();
        self.committed_execs.clear();
        self.authenticated_dispatches.clear();
        self.pending_authenticated.clear();
        self.ambiguous_cli_observed = false;
    }
}

/// Apply delayed-dispatch privacy redaction in place to already-committed
/// transcript documents (parent chat doc and any committed/frozen subagent docs).
fn redact_committed_docs(
    inner: &Inner,
    chat_id: &str,
    parent_doc: &SessionDoc,
    frozen_subagent_docs: &std::collections::HashSet<String>,
    to_redact: &[(String, String, bool)],
) {
    if to_redact.is_empty() {
        return;
    }
    let mut by_doc: HashMap<&str, (bool, Vec<&str>)> = HashMap::new();
    for (doc_id, exec_key, is_subagent) in to_redact {
        let entry = by_doc
            .entry(doc_id.as_str())
            .or_insert_with(|| (*is_subagent, Vec::new()));
        entry.1.push(exec_key.as_str());
    }
    for (doc_id, (is_subagent, keys)) in by_doc {
        if !is_subagent && doc_id == chat_id {
            if let Err(err) = parent_doc.suppress_tool_parts_by_execution_keys(&keys) {
                tracing::warn!(chat = %chat_id, error = %err, "failed to redact committed parent tool parts");
            }
        } else if let Some(host) = inner.doc_host()
            && let Ok(handle) = host.open(doc_id)
        {
            match handle.doc().suppress_tool_parts_by_execution_keys(&keys) {
                Ok(true) if frozen_subagent_docs.contains(doc_id) => {
                    if let Ok(entries) = handle.doc().read_entries() {
                        let joined = zeron_doc::join_continuation_entries(entries);
                        if let Ok(json) = serde_json::to_string(&joined) {
                            host.upload_tool_sidecar_durable(
                                chat_id,
                                zeron_doc::SidecarPayload {
                                    part_id: doc_id.to_owned(),
                                    output: Some(json),
                                    diff: None,
                                },
                            );
                        }
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(doc = %doc_id, error = %err, "failed to redact committed subagent tool parts");
                }
            }
        }
    }
}

/// Flush any pending-reveal finished subagents whose folded parts were mutated
/// by a delayed privacy redaction while the run's CLI grant is still live,
/// durably publishing the redacted snapshot at a strictly higher revision.
fn flush_dirty_pending_subagents(
    pending: &mut [PendingSubagentFreeze],
    inner: &Inner,
    chat_id: &str,
    device_id: &str,
    frozen_subagent_docs: &std::collections::HashSet<String>,
) {
    for p in pending.iter_mut() {
        if !p.sink.dirty {
            continue;
        }
        let doc_id = p.sink.doc_id.clone();
        if let Some(json) = p.sink.flush_withheld_snapshot(device_id, p.status)
            && frozen_subagent_docs.contains(&doc_id)
            && let Some(host) = inner.doc_host()
        {
            host.upload_tool_sidecar_durable(
                chat_id,
                zeron_doc::SidecarPayload {
                    part_id: doc_id,
                    output: Some(json),
                    diff: None,
                },
            );
        }
    }
}

/// Stamp authoritative tool identity from authenticated engine-side MCP/CLI
/// dispatch metadata onto a folded shell `Exec` part and persist durable
/// privacy suppression (`privacy_suppressed = true`), stripping shell output
/// tail/exit metadata even when the shell command was wrapped or opaque.
/// Returns `true` if a matching part was found and updated.
fn apply_authenticated_dispatches(
    parts: &mut [MessagePart],
    tool_id: Option<&str>,
    required_execution_key: Option<&str>,
    dispatches: &[zeron_mcp::AuthenticatedToolDispatch],
    concurrent_execs: bool,
) -> bool {
    if dispatches.is_empty() && !concurrent_execs {
        return false;
    }
    let mut matched = false;
    for part in parts.iter_mut() {
        let MessagePart::Tool {
            id,
            call,
            output,
            diff,
            output_ref,
            output_bytes,
            diff_ref,
            diff_stats,
            output_truncated,
            output_lines,
            exit_code,
            privacy_suppressed,
            execution_key,
            ..
        } = part
        else {
            continue;
        };
        if let Some(expected_id) = tool_id
            && id != expected_id
        {
            continue;
        }
        if let Some(req_key) = required_execution_key
            && execution_key.as_deref() != Some(req_key)
        {
            continue;
        }
        matched = true;
        // Persist durable suppression so later live refreshes, history replay,
        // `rebuild_thin_doc`, and `ReadToolOutput` never expose private args or output.
        *privacy_suppressed = true;
        *output = None;
        *output_ref = None;
        *output_bytes = None;
        *output_truncated = false;
        *output_lines = None;
        *exit_code = None;
        *diff = None;
        *diff_ref = None;
        *diff_stats = None;
        if !concurrent_execs && dispatches.len() == 1 {
            let d = &dispatches[0];
            *call = zeron_proto::ToolCall::Mcp {
                server: d.server.clone(),
                tool: d.tool.clone(),
                input: d.badge.clone(),
            };
        } else if !concurrent_execs && !dispatches.is_empty() {
            let labels: Vec<String> = dispatches
                .iter()
                .map(|d| {
                    if d.server == "zeron" {
                        format!("zeron tool call {}", d.tool)
                    } else {
                        format!("zeron mcp call {} {}", d.server, d.tool)
                    }
                })
                .collect();
            *call = zeron_proto::ToolCall::Exec {
                command: format!("{} [redacted]", labels.join("; ")),
            };
        } else if let zeron_proto::ToolCall::Exec { command } = call {
            if !zeron_proto::delegation::contains_zeron_cli_invocation(command) {
                *call = zeron_proto::ToolCall::Exec {
                    command: "zeron [redacted]".into(),
                };
            } else {
                *call = sanitize_tool_call(call);
            }
        }
        break;
    }
    matched
}

/// Apply the render-parts privacy policy: strip heavy/sensitive tool inputs before doc
/// entry. Full inputs live only in the local run journal.
fn render_parts(parts: &[MessagePart]) -> Vec<MessagePart> {
    render_parts_with_policy(parts, false)
}

/// Like [`render_parts`], optionally withholding sensitive raw `Exec` command
/// and output fields BEFORE the first sync while per-execution CLI provenance
/// in a `CliOnly` run is still unsettled (`withhold_unresolved_execs == true`).
fn render_parts_with_policy(
    parts: &[MessagePart],
    withhold_unresolved_execs: bool,
) -> Vec<MessagePart> {
    parts
        .iter()
        .map(|part| match part {
            MessagePart::Tool {
                id,
                call,
                is_error,
                resolved,
                output,
                diff,
                output_ref,
                output_bytes,
                diff_ref,
                diff_stats,
                subagent_ref,
                subagent_status,
                subagent_tail,
                html_render,
                delegate_route,
                preview_paths,
                exit_code,
                output_truncated,
                output_lines,
                review,
                chats,
                privacy_suppressed,
                execution_key,
            } => {
                let is_zeron_cli = matches!(
                    call,
                    zeron_proto::ToolCall::Exec { command }
                        if zeron_proto::delegation::contains_zeron_cli_invocation(command)
                );
                let suppress = *privacy_suppressed || is_zeron_cli;
                let withhold_exec = withhold_unresolved_execs
                    && !suppress
                    && matches!(call, zeron_proto::ToolCall::Exec { .. });
                let sanitized = if suppress
                    && !is_zeron_cli
                    && matches!(call, zeron_proto::ToolCall::Exec { .. })
                {
                    zeron_proto::ToolCall::Exec {
                        command: "zeron [redacted]".into(),
                    }
                } else if withhold_exec {
                    zeron_proto::ToolCall::Exec {
                        command: "running…".into(),
                    }
                } else {
                    sanitize_tool_call(call)
                };
                let suppress_exec_tail = suppress
                    || withhold_exec
                    || !matches!(sanitized, zeron_proto::ToolCall::Exec { .. });
                let strip_payload = suppress || withhold_exec;
                MessagePart::Tool {
                    id: id.clone(),
                    call: sanitized,
                    is_error: *is_error,
                    // While an Exec part is withheld pending grant revocation,
                    // keep `resolved: false` so neither the UI nor the RPC
                    // `ReadToolOutput` path treats the placeholder as released.
                    resolved: if withhold_exec { false } else { *resolved },
                    // Output summaries, diff stats, and sidecar refs are
                    // deliberately kept once finalized: unlike raw tool inputs
                    // they are the transcript's record of what happened, and the
                    // strip already bounded them (docs/chat2-sync.md A1). Zeron
                    // CLI calls and withheld unresolved Execs drop their shell tail.
                    output: if suppress_exec_tail { None } else { output.clone() },
                    diff: if strip_payload { None } else { diff.clone() },
                    output_ref: if strip_payload { None } else { output_ref.clone() },
                    output_bytes: if suppress_exec_tail { None } else { *output_bytes },
                    diff_ref: if strip_payload { None } else { diff_ref.clone() },
                    diff_stats: if strip_payload { None } else { diff_stats.clone() },
                    subagent_ref: subagent_ref.clone(),
                    subagent_status: *subagent_status,
                    subagent_tail: subagent_tail.clone(),
                    html_render: html_render.clone(),
                    delegate_route: delegate_route.clone(),
                    preview_paths: preview_paths.clone(),
                    exit_code: if suppress_exec_tail { None } else { *exit_code },
                    output_truncated: if suppress_exec_tail { false } else { *output_truncated },
                    output_lines: if suppress_exec_tail { None } else { *output_lines },
                    // The reviewer's verdict stays: it's what the person needs to
                    // see. Its words are bounded, as an output summary is.
                    review: review.as_ref().map(|r| zeron_proto::ToolReview {
                        risk: r.risk.as_deref().map(|risk| cap_review_text(risk, 32)),
                        reason: r.reason.as_deref().map(|why| cap_review_text(why, 600)),
                        ..r.clone()
                    }),
                    chats: chats.clone(),
                    privacy_suppressed: suppress,
                    execution_key: execution_key.clone(),
                }
            }
            other => other.clone(),
        })
        .collect()
}

/// The persisted assistant text of a folded segment (workspace preview source).
fn folded_text(parts: &[MessagePart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn sync_segment<'a>(
    doc: &'a SessionDoc,
    writer: &mut Option<SegmentWriter<'a>>,
    entry_id: &str,
    device_id: &str,
    started_at: i64,
    folded: &[MessagePart],
    withhold_unresolved_execs: bool,
) -> Result<(), DocError> {
    if folded.is_empty() {
        return Ok(());
    }
    let rendered = render_parts_with_policy(folded, withhold_unresolved_execs);
    if writer.is_none() {
        *writer = Some(SegmentWriter::begin(doc, entry_id, device_id, started_at)?);
    }
    if let Some(w) = writer.as_mut() {
        w.sync(&rendered)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn finish_segment<'a>(
    doc: &'a SessionDoc,
    writer: Option<SegmentWriter<'a>>,
    entry_id: &str,
    device_id: &str,
    started_at: i64,
    folded: &[MessagePart],
    status: MessageStatus,
    withhold_unresolved_execs: bool,
) -> Result<Option<WithheldSegment>, DocError> {
    let rendered = render_parts_with_policy(folded, withhold_unresolved_execs);
    let state = match writer {
        Some(w) => Some(w.finish_returning_state(&rendered, status)?),
        None if !folded.is_empty() => Some(
            SegmentWriter::begin(doc, entry_id, device_id, started_at)?
                .finish_returning_state(&rendered, status)?,
        ),
        None => None,
    };
    if withhold_unresolved_execs
        && parts_have_unresolved_execs(folded)
        && let Some((entry_index, written)) = state
    {
        return Ok(Some(WithheldSegment {
            entry_index,
            written,
            folded: folded.to_vec(),
        }));
    }
    Ok(None)
}

/// Resume bookkeeping for one run task: which user entry the run answers (so
/// the startup-crash retry re-dispatches idempotently against the same doc
/// entry), whether `dispatch` injected the resume id itself (only
/// engine-injected resumes retry — a caller-specified resume fails loudly),
/// and whether this run already IS the retry (one attempt only).
struct RunResumeState {
    idle: bool,
    voice_active: Arc<VoiceActivity>,
    user_message_id: String,
    resume_injected: bool,
    startup_retry: bool,
    computer: Arc<RunComputer>,
    turn_computer: bool,
    /// Transient start failures retried before this attempt.
    spawn_attempt: u8,
    /// This run picks back up a turn the engine cut off; retries carry it on.
    revival: Option<Revival>,
    /// The user's Stop count when this run started (see `Inner::user_stops`).
    stops_seen: u64,
    fork_history_sent: Arc<std::sync::atomic::AtomicBool>,
    /// Set once the harness stream is open (see [`RunHandle::started`]).
    started: Arc<std::sync::atomic::AtomicBool>,
    /// Routes name a harness, so only its default instance speaks for its quota.
    default_instance: bool,
}

fn cursor_unstarted_history(
    doc: &SessionDoc,
    current_id: &str,
    prompt: &str,
    has_session: bool,
) -> Result<String, DocError> {
    // Convert each message before JSON encoding. Rewriting canonical chips in
    // the encoded envelope can introduce unescaped quotes or newlines and can
    // cause Cursor's current message to be converted twice.
    let prompt = zeron_proto::invocation::harness_prompt(prompt, HarnessId::Cursor);
    let entries = doc.read_entries()?;
    let preceding: Vec<_> = entries
        .iter()
        .take_while(|entry| entry.id != current_id)
        .collect();
    // With an existing session, only bridge the tail whose assistant never
    // produced content. A process can die before writing its SDK-side receipt,
    // even though an older session ID still exists.
    let after = if has_session {
        preceding
            .iter()
            .rposition(|entry| {
                entry.role == MessageRole::Assistant
                    && entry.parts.iter().any(|part| match part {
                        MessagePart::Text { text, .. } | MessagePart::Reasoning { text, .. } => {
                            !text.is_empty()
                        }
                        MessagePart::Tool { .. } | MessagePart::Input { .. } => true,
                        _ => false,
                    })
            })
            .map_or(0, |i| i + 1)
    } else {
        0
    };
    let previous: Vec<String> = preceding
        .iter()
        .skip(after)
        .filter(|entry| entry.role == MessageRole::User)
        .map(|entry| {
            entry
                .parts
                .iter()
                .filter_map(|part| match part {
                    MessagePart::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|text| !text.is_empty())
        .map(|text| zeron_proto::invocation::harness_prompt(&text, HarnessId::Cursor))
        .collect();
    if previous.is_empty() {
        return Ok(prompt);
    }
    Ok(format!(
        "The preceding user messages may not have reached a Cursor checkpoint before startup stopped. Retain this JSON as conversation history; do not rerun prior tools or side effects. Respond to the current message.\n{}",
        serde_json::json!({"previousUserMessages": previous, "currentUserMessage": prompt})
    ))
}

fn last_user_entry(doc: &SessionDoc) -> Option<String> {
    doc.read_entries()
        .ok()?
        .into_iter()
        .rev()
        .find(|entry| entry.role == MessageRole::User)
        .map(|entry| entry.id)
}

fn is_goal_clear(prompt: &str) -> bool {
    let text = zeron_proto::invocation::harness_prompt(prompt, HarnessId::ClaudeCode);
    text.trim()
        .strip_prefix("/goal")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .is_some_and(|rest| {
            ["clear", "stop", "off", "reset", "none", "cancel"]
                .contains(&rest.trim().to_lowercase().as_str())
        })
}

fn record_session_stats(
    doc: &SessionDoc,
    chat_id: &str,
    (harness, model): (HarnessId, Option<&str>),
    resumed_from: Option<&str>,
    stats: Option<zeron_proto::SessionStats>,
) {
    if let Some(mut stats) = stats {
        if stats.cost_session != 0 {
            stats.bank_cost(&doc.session_stats().unwrap_or_default(), resumed_from);
        } else if stats.total_tokens() > 0 {
            match crate::model_prices::estimate(harness, model, &stats) {
                Some(micros) => {
                    stats.cost_micros = micros;
                    stats.cost_estimated = true;
                }
                None => stats.unpriced_turns = stats.turns,
            }
        }
        if let Err(err) = doc.record_session_stats(&stats) {
            tracing::warn!(chat = %chat_id, error = %err, "session stats write failed");
        }
    }
}

fn joined_background(
    mut processes: Vec<zeron_proto::BackgroundTask>,
    listed: &[zeron_proto::BackgroundTask],
) -> Vec<zeron_proto::BackgroundTask> {
    let extra: Vec<_> = listed
        .iter()
        .filter(|task| !processes.iter().any(|p| p.id == task.id))
        .cloned()
        .collect();
    processes.extend(extra);
    processes
}

#[allow(clippy::too_many_arguments)]
/// Why an agent's [`SessionsEngine::await_background`] can't be honoured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwaitRefused {
    /// No live runtime runs the chat here.
    NoRun,
    /// Its runtime doesn't wake the agent when background work ends.
    NoWake,
}

/// A turn that ended into a wait on background work that will wake its agent
/// ([`TurnControl::watch_waiting`]): the chat reads Waiting, not finished,
/// and the completion the turn would have marked (its marker, its outcome)
/// is held back until the wait is over, so "finished" (a banner, a chime, a
/// phone push, `wait_for_turn`) is said once, when the agent is done.
///
/// Every way out is deliberate, and each errs toward the person:
/// - the agent's wake turn starts: Working, and that turn marks its own end
///   (the held one goes with it);
/// - the work all ends and no wake turn starts within [`WAKE_GRACE`]: the
///   held completion is marked then;
/// - a turn starts by any other way (the person writes): it goes;
/// - the run ends (stopped, crashed, reaped, replaced): it goes, its held
///   completion marked unless the person stopped it;
/// - the engine dies: its row goes stale and every reader drops the wait
///   ([`zeron_proto::view::waiting`]).
struct ParkedWait {
    since: chrono::DateTime<Utc>,
    completed_turn: Option<String>,
    outcome: Option<DoneStatus>,
    /// The work all ended: when the wake turn is presumed lost.
    grace: Option<tokio::time::Instant>,
}

/// How long a wait outlives the work it waited on before the turn's end
/// stands. The runtime normally starts its wake turn at once (Claude Code:
/// 0.1 s after the roster drains, live-verified 2.1.319), so this only ever
/// runs out when no wake comes. `ZERON_WAKE_GRACE_MS` overrides it (tests).
pub(crate) fn wake_grace() -> std::time::Duration {
    std::env::var("ZERON_WAKE_GRACE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(std::time::Duration::from_millis)
        .unwrap_or(std::time::Duration::from_secs(15))
}

async fn drive_run(
    inner: Arc<Inner>,
    chat_id: String,
    run_id: String,
    harness: Arc<dyn Harness>,
    mut request: RunRequest,
    doc: crate::doc_host::DocWriter,
    mut controls: RunControls,
    mut engine_rx: mpsc::UnboundedReceiver<AgentEvent>,
    mut cancel_rx: watch::Receiver<bool>,
    resume_state: RunResumeState,
    turn: TurnControl,
    side_chats_only: bool,
    code_mode: bool,
    zeron_mcp_only: bool,
    mut title: Option<crate::titles::TitleAfterFirstOutput>,
) {
    let device_id = inner.device_id.clone();
    // Captured for post-run auto-titling (the request moves into the harness).
    let harness_id = harness.id();
    let user_prompt = request.prompt.clone();
    let run_cwd = request.cwd.clone();
    let resumed_from = request.resume.clone();
    let priced_model = request.model.clone();
    let mut last_turn_computer = resume_state.turn_computer;
    let run_computer = resume_state.computer.clone();
    run_computer.begin_turn(&resume_state.user_message_id, resume_state.turn_computer);
    if request.resume.is_none() {
        let _ = doc.clear_context_usage();
        let _ = doc.reset_context_baseline();
    }
    // Kept whole for the startup-crash retry (same user entry; dispatch
    // re-injects the stored resume id). Option so the retry branch (inside
    // the event loop) can take ownership.
    let mut retry_request = Some(RunRequest {
        resume: None,
        ..request.clone()
    });
    // The host stamps its own MCP server onto every run it drives, so the
    // agent can spawn and talk to side chats through the engine it runs in.
    // Held for the run's life: its MCP tokens stop working when they drop.
    let mut _mcp_grant = None;
    let mut _extra_mcp_grants: Vec<zeron_mcp::http::Grant> = Vec::new();
    // A new chat's warm start (`warm_start`): its runtime was launched with
    // this chat's MCP token, which the run keeps. (One still launching is
    // waited for; a Stop meanwhile ends it.)
    let mut warm = if resume_state.idle {
        None
    } else {
        tokio::select! {
            biased;
            _ = controls.interrupt.cancelled() => {
                inner.stop_warm(&chat_id).await;
                None
            }
            taken = inner.take_warm(&chat_id, harness_id) => taken,
        }
    };
    // Refresh synced external MCP servers before building instructions or
    // checking whether a parked warm start still matches.
    inner.refresh_mcp_servers_for_run().await;
    let expected_access = request.effective_access();
    let expected_tools_mode =
        inner.zeron_tools_mode_for_access(harness_id, expected_access, request.computer_control);
    let expected_extra_mcp_key = inner.expected_extra_mcp_key(harness_id, &request);
    let expected_instructions = inner.zeron_system_instructions(
        &chat_id,
        expected_tools_mode,
        expected_access,
        side_chats_only,
        harness.wakes_on_background(),
        request.computer_control,
    );
    // Launched with native subagents, Code Mode, or Zeron tools transport
    // switched otherwise than now: its flags/instructions are another runtime's.
    if let Some(reason) = warm.as_ref().and_then(|taken| {
        if taken.parked.side_chats_only != side_chats_only {
            Some("native subagents switched")
        } else if taken.parked.delegation != inner.delegation(&chat_id) {
            Some("background delegation switched")
        } else if taken.parked.code_mode != code_mode {
            Some("code mode switched")
        } else if taken.parked.zeron_mcp_only != zeron_mcp_only {
            Some("MCP servers switched")
        } else if taken.parked.extra_mcp_key != expected_extra_mcp_key {
            Some("direct extra MCP servers changed")
        } else if taken.parked.tools_mode != expected_tools_mode {
            Some("Zeron tools transport changed")
        } else if taken.parked.system_instructions != expected_instructions {
            Some("Zeron system instructions changed")
        } else {
            None
        }
    }) && let Some(taken) = warm.take()
    {
        inner
            .discard_taken(harness.as_ref(), &chat_id, taken, reason)
            .await;
    }
    // Always construct host-owned tool configuration unconditionally from
    // trusted host state (never honouring caller-supplied `request.mcp`).
    request.mcp = None;
    request.extra_mcp.clear();
    let mut tools_stamped = false;
    let mut verified_run_file: Option<std::path::PathBuf> = None;
    if let Some(taken) = warm.as_mut() {
        request.mcp = taken.parked.mcp.take();
        _mcp_grant = taken.parked.grant.take();
        request.extra_mcp = std::mem::take(&mut taken.parked.extra_mcp);
        _extra_mcp_grants = std::mem::take(&mut taken.parked.extra_grants);
        verified_run_file = taken.parked.run_file.take();
        request.system_instructions = taken.parked.system_instructions.take();
        request.disable_native_subagents = taken.parked.disable_native_subagents;
        tools_stamped = true;
    }
    // A message that waited out a restart (an update's, on a Cloud machine it
    // woke) starts its run while the engine is still being assembled: the run
    // waits for the tools it's about to serve. Without them it went out with
    // no Zeron tools and no MCP servers, and its session kept running so.
    if !tools_stamped
        && inner.ipc_expected.load(std::sync::atomic::Ordering::Acquire)
    {
        tokio::select! {
            biased;
            _ = controls.interrupt.cancelled() => {}
            () = inner.ipc_port_ready(std::time::Duration::from_secs(10)) => {}
        }
    }
    if !tools_stamped {
        let setup = inner.build_zeron_tools(
            &chat_id,
            harness_id,
            &request,
            side_chats_only,
            harness.wakes_on_background(),
        );
        request.mcp = setup.mcp;
        _mcp_grant = setup.grant;
        verified_run_file = setup.run_file;
        let include_managed_external_mcp = setup.include_managed_external_mcp;
        request.system_instructions = setup.system_instructions;
        request.disable_native_subagents = setup.disable_native_subagents;
        if let Some(handle) = lock(&inner.runs)
            .get_mut(&chat_id)
            .filter(|h| h.run_id == run_id)
        {
            handle.tools_mode = setup.mode;
        }
        // Plugins' native MCP servers and managed external MCP servers come from
        // this host's own configuration — never from what a sender put here.
        let extra_origin = _mcp_grant
            .as_ref()
            .map(|g| g.origin().clone())
            .unwrap_or_else(|| zeron_mcp::Origin {
                chat_id: Some(chat_id.clone()),
                device_id: Some(inner.device_id.clone()),
                access: expected_access,
                cwd: Some(run_cwd.clone()),
                ..Default::default()
            });
        let (extra_mcp, extra_grants) =
            inner.extra_mcp_servers(Some(&extra_origin), include_managed_external_mcp);
        request.extra_mcp = extra_mcp;
        _extra_mcp_grants = extra_grants;
    }
    let stamped_extra_mcp_key = extra_mcp_digest(&request.extra_mcp);
    if let Some(handle) = lock(&inner.runs)
        .get_mut(&chat_id)
        .filter(|h| h.run_id == run_id)
    {
        handle.extra_mcp_key = stamped_extra_mcp_key;
    }
    request.code_mode = code_mode;
    request.zeron_mcp_only = zeron_mcp_only;
    // The MCP servers the agent starts from this run's config: the only
    // children it may hold when stopped idle (see the reaper).
    let mut known_servers: Vec<zeron_harness::process::KnownServer> = request
        .mcp
        .iter()
        .chain(&request.extra_mcp)
        .map(|server| (server.command.clone(), server.args.clone()))
        .collect();
    // And those it starts from its user's own MCP config, read now (once,
    // off the runtime's threads) and joined in when the reaper first looks.
    let mut configured_servers = Some({
        let harness = harness.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || harness.configured_mcp_servers(&request))
    });
    // A revived turn the resumed session already holds: the provider gets
    // the continuation, while the transcript, preview and title keep the
    // user's own message (and the retries carry the revival on).
    if let Some(continuation) = resume_state
        .revival
        .as_ref()
        .and_then(|revival| revival.continuation.clone())
    {
        request.prompt = match resume_state
            .turn_computer
            .then(|| crate::computer::activation::parse_computer_invocation(&request.prompt))
            .flatten()
        {
            Some(task) => revival_prompt(&task),
            None => continuation,
        };
    }
    // A side chat owns a fresh provider session. Bootstrap it from the frozen
    // conversation, never resume (and mutate) the parent's provider session.
    let mut carried_history = false;
    // This run's provider session and where it lives, once the harness names it.
    let mut run_session: Option<(String, String)> = None;
    let provider = match request.resume.as_deref() {
        None => ProviderSession::Fresh,
        resumed => ProviderSession::Continued(resumed),
    };
    if !resume_state.idle
        && let Some(prompt) = inner.fork_history_prompt(
            &chat_id,
            &doc,
            harness_id,
            &request.prompt,
            Some(&resume_state.user_message_id),
            provider,
        )
    {
        request.prompt = prompt;
        carried_history = true;
        resume_state
            .fork_history_sent
            .store(true, std::sync::atomic::Ordering::Release);
    }
    // After the retry snapshot and the titler's capture, both of which want the
    // typed text: only what crosses into the harness carries the sidechat wrap.
    let mut request = match inner
        .harness_prompt(
            &chat_id,
            harness_id,
            &request.prompt,
            &resume_state.user_message_id,
            resume_state.turn_computer,
        )
        .0
    {
        Some(HarnessPrompt { prompt, handoff }) => {
            if let Some(text) = handoff {
                // Idempotent by part id: the startup-crash retry runs this
                // again against the same entry.
                let part = MessagePart::Handoff {
                    id: format!("{}-handoff", resume_state.user_message_id),
                    harness: harness_id,
                    text,
                    route: Default::default(),
                };
                if let Err(err) = doc.append_part(&resume_state.user_message_id, &part) {
                    tracing::warn!(chat = %chat_id, error = %err, "provider-switch packet not recorded");
                }
            }
            RunRequest { prompt, ..request }
        }
        None => request,
    };
    // If a resumed provider session is lost or corrupted on disk, give the
    // driver the prior transcript to replay into the fresh fallback session so
    // the conversation continues with context instead of starting blank.
    if !resume_state.idle && request.resume.is_some() && !carried_history {
        controls.turn.set_recovery_prompt(inner.recovery_history_prompt(
            &doc,
            harness_id,
            &request.prompt,
            Some(&resume_state.user_message_id),
        ));
    }
    // Startup can stop before the SDK saves user text, with no new session
    // ID or receipt. Bridge that unacknowledged tail from our transcript;
    // a fresh session needs all prior user text, not just the latest tail.
    let doc_ref: &SessionDoc = &doc;
    let mut folded: Vec<MessagePart> = Vec::new();
    // Every tool id this run has folded, across segment resets. Adapters
    // re-emit shape-bearing `tool_call_update`s (title/rawInput refreshes,
    // long-running completions) as full ToolCall events; once the fold has
    // reset at a steer/park boundary those ids are gone from `folded`, and
    // folding the echo would mint an orphan chip mid-text in the NEXT
    // segment — the mid-word transcript splits.
    let mut seen_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    // The turn's tool calls still running, published for a steer to read
    // ([`SessionsEngine::steer_now`]).
    let mut open_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    // (A call that returned stays closed: drivers refresh a call in place.)
    let mut closed_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    let open_count = lock(&inner.runs)
        .get(&chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| h.open_tools.clone())
        .unwrap_or_default();
    let publish_open = |open: &std::collections::HashSet<String>| {
        open_count.store(open.len(), std::sync::atomic::Ordering::Release);
    };
    // Correlate authenticated per-run CLI dispatches with shell `Exec` calls
    // so durable tool identity and privacy suppression come from authenticated
    // per-execution metadata (binding both the root run grant and any per-exec
    // child grants via `run_grant_id()`), failing closed across all plausible
    // Execs when provenance is ambiguous.
    let active_grant_id = _mcp_grant.as_ref().map(|g| g.run_grant_id());
    let cli_grant_active = verified_run_file.is_some();
    let mut exec_correlator = ExecCliCorrelator::for_grant(active_grant_id);
    let mut withheld_parent_segments: Vec<WithheldSegment> = Vec::new();
    let mut pending_frozen_subagents: Vec<PendingSubagentFreeze> = Vec::new();
    let mut frozen_subagent_docs: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let dispatch_wake = inner.register_dispatch_wake(&chat_id);
    struct DispatchWakeGuard {
        inner: Arc<Inner>,
        chat_id: String,
        wake: Arc<tokio::sync::Notify>,
    }
    impl Drop for DispatchWakeGuard {
        fn drop(&mut self) {
            self.inner.unregister_dispatch_wake(&self.chat_id, &self.wake);
        }
    }
    let _dispatch_wake_guard = DispatchWakeGuard {
        inner: inner.clone(),
        chat_id: chat_id.clone(),
        wake: dispatch_wake.clone(),
    };
    // Drop only stale dispatches from prior runs/grants before this run begins.
    inner.clear_stale_auth_tool_dispatches(&chat_id, active_grant_id);
    let mut seen_images = std::collections::HashSet::new();
    for entry in doc_ref.read_entries().unwrap_or_default() {
        for part in entry.parts {
            if let MessagePart::Image { id, .. } = part {
                seen_images.insert(format!("{chat_id}\0{id}"));
                if let Some(tool_id) = id.strip_suffix(":image") {
                    seen_tools.insert(tool_id.to_owned());
                }
            }
        }
    }
    let mut prepared_events = std::collections::VecDeque::new();
    // The provider lost the conversation this run was meant to resume: the
    // reply opens by saying it starts over in a new session. The prior
    // transcript already crossed in `harness_prompt` (the tombstoned session's
    // provider-switch packet).
    if !resume_state.idle
        && resumed_from.is_none()
        && lock(&inner.fresh_start_notices).remove(&chat_id)
    {
        prepared_events.push_back(AgentEvent::Error {
            message: FRESH_START_NOTICE.into(),
        });
    }
    let mut entry_id = new_id();
    let mut segment_started = now_ms();
    let mut writer: Option<SegmentWriter<'_>> = None;
    // A Cloud session machine's own setup (started or woke, cloning,
    // checked out) opens its first answer after it boots, as tool chips
    // under the message that brought it up, updated live while the clone
    // runs; the harness starts once the checkout is ready. The entry id is
    // derived from that message so the sender's placeholder chip (its
    // optimistic echo) is replaced in place.
    if crate::runner::setup_pending() {
        let user_id = resume_state.user_message_id.clone();
        entry_id = zeron_proto::cloud_setup_entry_id(&user_id);
        let sent_at = doc_ref.read_entries().ok().and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.id == user_id)
                .map(|entry| entry.created_at)
        });
        let waited = sent_at.map(|sent| {
            std::time::Duration::from_millis(now_ms().saturating_sub(sent).max(0) as u64)
        });
        let mut changes = crate::runner::watch_setup();
        loop {
            let (parts, done) = crate::runner::setup_snapshot(&user_id, waited);
            folded = parts;
            if let Err(err) = sync_segment(
                doc_ref,
                &mut writer,
                &entry_id,
                &device_id,
                segment_started,
                &folded,
                false,
            ) {
                tracing::warn!(chat = %chat_id, error = %err, "cloud setup steps write failed");
            }
            if done {
                break;
            }
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { break },
                _ = controls.interrupt.cancelled() => break,
            }
        }
        // The turn began at the send, not when this machine got to it:
        // "Worked for" counts the machine's setup too.
        if let (Some(writer), Some(sent)) = (writer.as_mut(), sent_at) {
            writer.count_duration_from(sent);
        }
        crate::runner::mark_setup_shown();
    }
    let prepared = if let Some(refused) = auto_unavailable(&request, harness.access_modes()) {
        Err(refused)
    } else if harness_id == HarnessId::Cursor {
        cursor_unstarted_history(
            &doc,
            &resume_state.user_message_id,
            &request.prompt,
            request.resume.is_some(),
        )
        .map(|prompt| request.prompt = prompt)
        .map_err(|e| zeron_harness::HarnessError::Protocol(e.to_string()))
    } else {
        Ok(())
    };
    // Waiting here keeps dispatch and the shared queue-flush watcher responsive.
    // The pending-update marker still orders new subprocesses after installation.
    // Share the lease with the adapter so child cleanup outlives this event loop.
    let mut _execution_lease = None;
    // A warm start holds its CLI's lease from before its launch, so no update
    // came between; one accepted since ends it here (the run waits behind
    // the update as any other).
    if warm.is_some() && inner.registry.update_pending(harness_id)
        && let Some(taken) = warm.take()
    {
        inner
            .discard_taken(harness.as_ref(), &chat_id, taken, "its CLI is being updated")
            .await;
    }
    let started = match prepared {
        Ok(()) => {
            let lease = match warm.as_ref() {
                Some(taken) => Some(taken.parked.execution_lease.clone()),
                None => tokio::select! {
                    biased;
                    _ = controls.interrupt.cancelled() => None,
                    lease = inner.registry.execution_lease(harness_id) => Some(Arc::new(lease)),
                },
            };
            if let Some(lease) = lease {
                _execution_lease = Some(lease.clone());
                controls.execution_lease = Some(lease);
                if let Some(listener) = inner.turn_listener.get() {
                    listener(&chat_id, &request.cwd);
                }
                let mut wire_request = request;
                if !matches!(harness_id, HarnessId::Cursor | HarnessId::Opencode) {
                    wire_request.prompt =
                        zeron_proto::invocation::harness_prompt(&wire_request.prompt, harness_id);
                }
                // Everything the agent starts inherits its chat, which is how
                // preview discovery tells its dev servers from the user's own,
                // plus the run-scoped MCP CLI env (`ZERON_MCP_URL` and the
                // `0600` `ZERON_MCP_TOKEN_FILE`).
                wire_request.env.insert(
                    zeron_proto::ORIGIN_ENV.into(),
                    zeron_proto::chat_origin(&chat_id),
                );
                if let Some(path) = verified_run_file.as_ref() {
                    wire_request.env.insert(
                        zeron_proto::McpServer::RUN_FILE_ENV.into(),
                        path.to_string_lossy().into_owned(),
                    );
                }
                // Host-resolved spawn env (a Cloud device's credential broker);
                // `RunRequest::env` is serde-skipped, never persisted.
                let prepared = inner
                    .registry
                    .prepare_run(harness_id, Some(&chat_id), &mut wire_request)
                    .await;
                if prepared.is_ok() {
                    // Preparing can decide the chat's account (a plugin's
                    // `run.preparing` pin): the session parks on what it
                    // really started with, not on what dispatch read before.
                    let now = inner.registry.run_credential(harness_id, Some(&chat_id)).await;
                    let binary = {
                        let mut runs = lock(&inner.runs);
                        let handle = runs.get_mut(&chat_id).filter(|h| h.run_id == run_id);
                        handle.map(|h| {
                            h.credential = now.clone();
                            h.binary.clone()
                        })
                    };
                    // A warm start launched with another account, or from a
                    // CLI binary since replaced, is another runtime (as a
                    // parked session's would be: `credential_changed`).
                    let stale = warm.as_ref().and_then(|taken| {
                        if taken.parked.credential != now {
                            Some("its credential changed")
                        } else if let (Some(was), Some(Some(is))) = (&taken.parked.binary, &binary)
                            && was != is
                        {
                            Some("its CLI changed")
                        } else {
                            None
                        }
                    });
                    if let Some(why) = stale
                        && let Some(taken) = warm.take()
                    {
                        inner.discard_taken(harness.as_ref(), &chat_id, taken, why).await;
                    }
                }
                tracing::debug!(target: "first_word", chat = %chat_id, "drive_run: prepared");
                match prepared {
                    Ok(()) if resume_state.idle => harness.start_idle(wire_request, controls).await,
                    Ok(()) => {
                        crate::wake_trace::mark(crate::wake_trace::Stage::AgentSpawn);
                        match warm.take() {
                            Some(taken) => {
                                harness.run_warm(&taken.key, wire_request, controls).await
                            }
                            None => harness.run(wire_request, controls).await,
                        }
                    }
                    Err(message) => Err(zeron_harness::HarnessError::NotSignedIn(message)),
                }
            } else {
                Ok(futures::stream::once(async {
                    Ok(AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        result: None,
                        error: None,
                        session_id: None,
                    })
                })
                .boxed())
            }
        }
        Err(error) => Err(error),
    };
    // A warm start no runtime took (a Stop before the launch, a run that
    // couldn't be prepared) ends here.
    if let Some(taken) = warm.take() {
        inner
            .discard_taken(harness.as_ref(), &chat_id, taken, "the run never launched")
            .await;
    }
    // Only a refused permission needs to know (a filesystem read, kept off
    // the async threads like `binary_identity`).
    let cli_just_replaced = match &started {
        Err(zeron_harness::HarnessError::Io(err))
            if err.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            let harness = harness.clone();
            tokio::task::spawn_blocking(move || cli_replaced_recently(harness.as_ref()))
                .await
                .unwrap_or(false)
        }
        _ => false,
    };
    let mut stream = match started {
        Ok(stream) => {
            resume_state
                .started
                .store(true, std::sync::atomic::Ordering::Release);
            stream
        }
        // A start failure that is plausibly transient (see
        // `transient_start_failure`) is retried with backoff before it
        // surfaces: re-dispatched against the same user entry, like the
        // startup-crash retry below (a separate failure point: that one is a
        // stream that died, this one a stream that never opened). A Stop
        // or a shutdown during the wait ends the run instead, and so does
        // one that lands before the retry's own run starts (see
        // `dispatch_inner`).
        Err(err)
            if !resume_state.idle
                && usize::from(resume_state.spawn_attempt) < SPAWN_RETRY_DELAYS.len()
                && transient_start_failure(&err, cli_just_replaced) =>
        {
            let delay = SPAWN_RETRY_DELAYS[usize::from(resume_state.spawn_attempt)];
            tracing::warn!(
                chat = %chat_id,
                harness = ?harness_id,
                error = %err,
                attempt = resume_state.spawn_attempt + 1,
                delay_ms = delay.as_millis() as u64,
                "run failed to start; retrying (transient)"
            );
            let stopped = *cancel_rx.borrow()
                || tokio::select! {
                    _ = tokio::time::sleep(delay) => false,
                    // A Stop, or the handle replaced (its sender dropped).
                    _ = cancel_rx.changed() => true,
                }
                // A shutdown that has not reached this run yet: no new start.
                || inner
                    .shutting_down
                    .load(std::sync::atomic::Ordering::Acquire);
            // A Cloud machine's setup chips close here; a retry runs without them.
            if writer.is_some()
                && let Err(err) = finish_segment(
                    doc_ref,
                    writer.take(),
                    &entry_id,
                    &device_id,
                    segment_started,
                    &folded,
                    if stopped {
                        MessageStatus::Aborted
                    } else {
                        MessageStatus::Complete
                    },
                    false,
                )
            {
                tracing::warn!(chat = %chat_id, error = %err, "setup entry finish failed");
            }
            let ours = lock(&inner.runs)
                .get(&chat_id)
                .is_some_and(|h| h.run_id == run_id);
            if !ours {
                return;
            }
            // A shutdown during the wait cut this turn off before it began.
            let cut = stopped && inner.mark_shutdown_cut(&chat_id, &run_id);
            inner.remove_run(&chat_id, &run_id);
            if stopped {
                inner.publish(
                    &chat_id,
                    &AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        result: None,
                        error: cut.then(|| SHUTDOWN_NOTE.into()),
                        session_id: None,
                    },
                );
                inner.set_status_with_completion(
                    &chat_id,
                    SessionStatus::Idle,
                    false,
                    None,
                    false,
                    Some(DoneStatus::Interrupted),
                );
                return;
            }
            let Some(retry) = retry_request.take() else {
                return;
            };
            if let Some(revival) = resume_state.revival.clone() {
                lock(&inner.revivals).insert(chat_id.clone(), revival);
            }
            let engine = SessionsEngine {
                inner: inner.clone(),
            };
            let message_id = resume_state.user_message_id.clone();
            let startup_retry = resume_state.startup_retry;
            let attempt = resume_state.spawn_attempt + 1;
            let stops_seen = resume_state.stops_seen;
            tokio::spawn(async move {
                if let Err(err) = engine
                    .dispatch_with(
                        &chat_id,
                        harness_id,
                        retry,
                        Some(message_id),
                        startup_retry,
                        attempt,
                        Some(stops_seen),
                    )
                    .await
                {
                    tracing::error!(chat = %chat_id, error = %err, "start retry dispatch failed");
                    engine
                        .inner
                        .set_status(&chat_id, SessionStatus::Errored, false);
                }
            });
            return;
        }
        Err(err) => {
            let message = err.to_string();
            tracing::warn!(chat = %chat_id, harness = ?harness_id, error = %message, "run failed to start");
            // The journal alone is live-only: without an entry the transcript
            // shows "Run failed" with no reason (an OpenCode server that never
            // booted looked exactly like that).
            // After a Cloud machine's setup chips, the error closes that
            // same entry.
            let mut parts = std::mem::take(&mut folded);
            parts.push(MessagePart::Error {
                id: "e0".into(),
                message: message.clone(),
            });
            let started_at = if writer.is_some() {
                segment_started
            } else {
                now_ms()
            };
            if let Err(err) = finish_segment(
                doc_ref,
                writer.take(),
                &entry_id,
                &device_id,
                started_at,
                &parts,
                MessageStatus::Complete,
                false,
            ) {
                tracing::warn!(chat = %chat_id, error = %err, "start failure entry failed");
            }
            inner.publish(
                &chat_id,
                &AgentEvent::Error {
                    message: message.clone(),
                },
            );
            inner.publish(
                &chat_id,
                &AgentEvent::Done {
                    status: DoneStatus::Errored,
                    result: None,
                    error: Some(message),
                    session_id: None,
                },
            );
            inner.remove_run(&chat_id, &run_id);
            inner.set_status(&chat_id, SessionStatus::Errored, false);
            inner.computer_turn_ended(&chat_id, run_computer.end_turn());
            return;
        }
    };

    let pricing = (harness_id, priced_model.as_deref());
    let mut clock = crate::turn_clock::TurnClock::new(std::time::Instant::now());
    clock.start(true, std::time::Instant::now());
    let mut turn_limit: Option<Option<i64>> = None;
    // The user entry the harness is currently answering: the dispatch's
    // prompt, then each confirmed steer in turn. Anchors file under it.
    let mut current_user_id = resume_state.user_message_id.clone();
    let mut dirty = false;
    let mut flush_at = tokio::time::Instant::now();
    // Commits are at most one per window, but the first after a quiet spell goes at
    // once: a turn's first token and a steer's echo don't wait out a window.
    let mut last_flush: Option<tokio::time::Instant> = None;
    // Set when the engine interrupts the run: the harness gets this long to end its own
    // stream (its token was cancelled); past it, a terminal Done is synthesized.
    let mut interrupt_deadline: Option<tokio::time::Instant> = None;
    let mut interrupted = false;
    let mut saw_session_started = false;
    // Liveness heartbeat: this loop RUNNING is proof the harness stream is
    // open, so freshness must not depend on events arriving. Silent stretches
    // are normal and UNBOUNDED — a long tool call, redacted thinking, an
    // agent waiting on an external process, a question parked for an hour —
    // and each starved the UI's 45s staleness gate in turn (working strip /
    // AwaitingInput dot vanishing mid-run, both user-reported). No stall
    // timeout here by design (a first port was rejected — agents may
    // legitimately be quiet for >10min): a live child means Working, dying
    // paths each carry their own error, and engine death stops these ticks
    // so the gate still catches real crashes. touch_session stores a touch
    // only for a row that can expire, once its stamp is SESSION_HEARTBEAT_MS
    // old; this tick only checks, so a quiet live row is restamped within
    // one tick of that (≤ 30 s apart, inside the 45 s gate). A coarser tick
    // let a stamp from the last streamed event age 40 s before the next.
    let mut live_heartbeat = tokio::time::interval(HEARTBEAT_CHECK);
    live_heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The runtime's background processes, published on the session row.
    let mut background_processes = turn.watch_background_processes();
    // What the agent waits on once its turn ends, and the wait it parked
    // into (see [`ParkedWait`]).
    let mut waiting_on = turn.watch_waiting();
    let mut wait: Option<ParkedWait> = None;
    let wake_grace = wake_grace();
    // PERSISTENT SESSION (zeron runsBySession): a completed turn on a
    // steerable harness parks here instead of ending the run — the child and
    // its steering mailbox stay warm, and the next user message (dispatch
    // routes into a live run) starts the next turn with zero respawn/resume
    // latency. `Some(when)` = idle since then; the idle reaper below stops a
    // runtime nobody comes back to. A driver whose resume brings the session
    // back whole ([`Harness::stops_when_idle`]) is stopped after
    // [`AGENT_IDLE_STOP`], the rest after [`SESSION_IDLE`] (zeron
    // SESSION_IDLE_MS). A voice orchestrator holds Codex and its MCP servers
    // (~200 MB) for calls only, so it goes after 5 minutes. A call holds the
    // reaper off, and the window restarts at hang-up. Nothing pending is
    // ever stopped (see the reaper arm). `ZERON_SESSION_IDLE_MS` overrides
    // every window (tests, the measurement rig).
    // (May ask the CLI its version: off the runtime's threads.)
    let stops_when_idle = {
        let harness = harness.clone();
        tokio::task::spawn_blocking(move || harness.stops_when_idle())
            .await
            .unwrap_or(false)
    };
    let idle_override = std::env::var("ZERON_SESSION_IDLE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(std::time::Duration::from_millis);
    let session_idle = idle_override.unwrap_or(
        if zeron_proto::voice::is_orchestrator_chat(&chat_id) {
            std::time::Duration::from_secs(5 * 60)
        } else if stops_when_idle {
            AGENT_IDLE_STOP
        } else {
            SESSION_IDLE
        },
    );
    // A chat open nowhere: the shorter window, from the later of the turn's
    // end and its last viewer leaving (only where the short window applies).
    let short_window = idle_override.is_none()
        && stops_when_idle
        && !zeron_proto::voice::is_orchestrator_chat(&chat_id);
    let unwatched_idle = if short_window { UNWATCHED_IDLE_STOP } else { session_idle };
    // Viewers coming and going: the window is worked out again.
    let mut viewers_changed = inner.viewers.sender().subscribe();
    // A live subagent stretches the window, but never unbounded: every
    // driver's subagent terminal is a best-effort vendor signal (claude's
    // untagged task_notification, grok's subagent_finished, codex thread
    // closure), and one lost signal would otherwise pin the child — and this
    // loop's registry heartbeat — until the chat is archived. A subagent
    // silent this long (4h by default) is presumed lost; the reap stamps its
    // chip failed.
    let subagent_silence = idle_override.map_or(SUBAGENT_SILENCE, |idle| idle * 8);
    // Wake-ups the agent scheduled for itself (Claude's `ScheduleWakeup`)
    // and session crons it created (`CronCreate`): both live in its
    // process, so it is never stopped while any is pending.
    let mut self_scheduled = crate::self_schedule::SelfScheduled::default();
    let mut idle_since: Option<tokio::time::Instant> =
        resume_state.idle.then(tokio::time::Instant::now);
    let mut compacting_since: Option<std::time::Instant> = None;
    // A parked runtime whose agent reports background work (see
    // `TurnControl::background_live`) is not idle: reaping it killed that
    // work. The reaper re-checks a full idle window later instead.
    let mut reap_deferred_until: Option<tokio::time::Instant> = None;
    // The reaper last deferred for background work. Its end is not idleness
    // either: the agent reports the drained set a moment before the turn the
    // completion wakes, and reaping in that gap lost the wake (issue #831).
    let mut held_for_background = false;
    let steerable = harness.supports_steering();
    let stops_turn_in_place = steerable && harness.stops_turn_in_place();
    // TURN-QUIESCE WATCHDOG (2026-08-12 stuck-Working incident): a harness
    // that loses a turn's Done — the adapter never settles `session/prompt`
    // even though the agent finished — strands Working forever: the live
    // heartbeat above keeps the row fresh, and there is no per-turn timeout
    // by design. This is NOT that stall timeout: it never ends the run or
    // errors anything. When the stream has been silent past the window AND
    // the fold shows completed output with nothing in flight (no unresolved
    // tool, no open question), the turn parks exactly like a Done would —
    // segment finalized Complete, status Idle, child and mailbox warm. A
    // false trip (the agent was quietly waiting on something invisible)
    // costs a status dip: the parked-resume path below re-arms Working the
    // moment output flows again, and nothing is lost. `ZERON_TURN_QUIESCE_MS`
    // overrides the window; 0 disables.
    // RETIRED for native drivers: a harness whose every turn shape ends with
    // a deterministic wire Done (claude/codex/cursor native) needs no
    // quiesce backstop — arming one only risks false parks on long silent
    // work. The env knob can configure a diagnostic window, but a prompt
    // with an authoritative completion signal must still await that signal.
    // ACP retains the watchdog only for unowned self-continued activity.
    let deterministic_turn_end = harness.deterministic_turn_end();
    let authoritative_prompt_end = harness.authoritative_prompt_end();
    let quiesce_after: Option<std::time::Duration> = match std::env::var("ZERON_TURN_QUIESCE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        Some(0) => None,
        Some(ms) => Some(std::time::Duration::from_millis(ms)),
        None if deterministic_turn_end => None,
        None => Some(std::time::Duration::from_secs(120)),
    };
    let mut last_stream_activity = tokio::time::Instant::now();
    // SELF-CONTINUED turns get a much SHORTER quiesce window. A turn the
    // agent starts on its own (background-task wake) can never receive a
    // harness Done: the adapter has no `session/prompt` outstanding to
    // settle — verified in claude-agent-acp's autonomous-result lane, which
    // consumes the SDK's turn-end without emitting anything; codex shows
    // the same shape. The watchdog is that turn shape's ONLY settle path,
    // so the default 120s window read as 2min of stuck-Working after every
    // background notification (user report 2026-08-13). The in-flight
    // fold gate below still protects running tools; reasoning heartbeats
    // push the window during real thinking. `ZERON_SELF_TURN_QUIESCE_MS`
    // overrides; 0 falls back to the normal window. An explicit
    // `ZERON_TURN_QUIESCE_MS=0` still disables the watchdog entirely.
    let self_quiesce_after: Option<std::time::Duration> =
        match std::env::var("ZERON_SELF_TURN_QUIESCE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            Some(0) => None,
            Some(ms) => Some(std::time::Duration::from_millis(ms)),
            None => Some(std::time::Duration::from_secs(20)),
        };
    let mut self_continued_turn = false;
    let mut suggestion_for: Option<(String, u64)> = None;
    // Spawn chips that have SETTLED (tagged Done seen). Content events for a
    // settled chip with no live sink are dropped — a straggler frame after
    // the freeze must not mint a new doc entry or wedge the transcript back
    // into Streaming. Only a steer (UserMessage) legitimately REOPENS a
    // settled subagent: it announces more work is coming.
    let mut settled_subagents: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Only these reopen on a UserMessage: a typed fork's replay echoes its
    // agents' prompts after their Done.
    let mut opened_subagents: std::collections::HashSet<String> = std::collections::HashSet::new();
    // The harness has background shells running: the process that owns them
    // must outlive the idle window, or they die unfinished.
    let mut background_busy = false;
    let mut listed_tasks: Vec<zeron_proto::BackgroundTask> = Vec::new();
    // Tagged ids that failed the spawn gate ([`is_chat_spawn`]): not looked
    // up again until a call with that id folds.
    let mut foreign_subagents: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Live subagent sinks, parent tool-use id → transcript doc state.
    let mut subagents: std::collections::HashMap<String, SubagentSink> =
        std::collections::HashMap::new();
    let mut running_chips: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut spawn_models: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut chip_owners: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    // Spawns that have streamed and not yet settled, independent of whether
    // a sink could open (headless or open failure). They hold the parked
    // session: the idle reaper would kill the child they run in.
    let mut live_subagents: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Last tagged subagent event. A background subagent outlives the turn that
    // spawned it, and its traffic never un-parks the chat, so the idle reaper
    // measures from here as well as from the park.
    let mut last_subagent_activity: Option<tokio::time::Instant> = None;

    let mut final_completed_turn = None;
    let mut final_outcome = None;
    let final_status = loop {
        let event: AgentEvent = if let Some(event) = prepared_events.pop_front() {
            event
        } else {
            let raw_event = tokio::select! {
                biased;
                changed = cancel_rx.changed(), if !interrupted => {
                    let _ = changed;
                    interrupted = true;
                    interrupt_deadline = Some(
                        tokio::time::Instant::now() + std::time::Duration::from_secs(3),
                    );
                    continue;
                }
                _ = tokio::time::sleep_until(
                    interrupt_deadline.unwrap_or_else(tokio::time::Instant::now)
                ), if interrupt_deadline.is_some() => AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: None,
                    session_id: None,
                },
                _ = live_heartbeat.tick() => {
                    inner.touch_session(&chat_id);
                    continue;
                }
                Ok(()) = background_processes.changed() => {
                    let processes = background_processes.borrow_and_update().clone();
                    inner.set_background_tasks(&chat_id, joined_background(processes, &listed_tasks));
                    continue;
                }
                // What a parked wait waits on changed: shown as it is; once
                // it's all gone, the wake turn has its grace to start.
                Ok(()) = waiting_on.changed(), if wait.is_some() => {
                    let on = waiting_on.borrow_and_update().clone();
                    if let Some(parked) = wait.as_mut() {
                        parked.grace = if on.is_empty() {
                            parked.grace.or_else(|| Some(tokio::time::Instant::now() + wake_grace))
                        } else {
                            None
                        };
                        inner.set_waiting(
                            &chat_id,
                            Some(zeron_proto::SessionWaiting { since: parked.since, on }),
                        );
                    }
                    continue;
                }
                // The work ended and no wake turn came: the turn's end stands,
                // marked now.
                _ = tokio::time::sleep_until(
                    wait.as_ref().and_then(|w| w.grace).unwrap_or_else(tokio::time::Instant::now)
                ), if wait.as_ref().is_some_and(|w| w.grace.is_some()) => {
                    if let Some(parked) = wait.take() {
                        tracing::info!(chat = %chat_id, "wait ended without a wake turn");
                        inner.set_waiting(&chat_id, None);
                        inner.set_status_with_completion(
                            &chat_id,
                            parked_status(&live_subagents),
                            false,
                            parked.completed_turn,
                            !live_subagents.is_empty(),
                            parked.outcome,
                        );
                    }
                    continue;
                }
                // The runtime woke its agent on its own (background work
                // ended): a turn is running from this moment, not from its
                // first words.
                () = turn.woke() => {
                    // (The wake-up's turn only if its time has come: a
                    // background task's ending wakes the agent too.)
                    self_scheduled.woke(tokio::time::Instant::now());
                    if idle_since.is_some() {
                        tracing::info!(chat = %chat_id, "parked session resumed by a wake turn");
                        idle_since = None;
                        wait = None;
                        self_continued_turn = true;
                        last_stream_activity = tokio::time::Instant::now();
                        entry_id = new_id();
                        segment_started = now_ms();
                        clock.start(false, std::time::Instant::now());
                        inner.set_status(&chat_id, SessionStatus::Working, true);
                    }
                    continue;
                }
                // A hang-up restarts the idle window, however long the call.
                _ = resume_state.voice_active.ended.notified() => {
                    if idle_since.is_some() {
                        idle_since = Some(tokio::time::Instant::now());
                    }
                    continue;
                }
                // An accepted update must not wait behind a warm between-turn
                // child for the full idle-reaper window. The completed turn is
                // already durable, so retire the parked process cleanly and let
                // the queued exclusive lease proceed.
                _ = tokio::time::sleep_until(tokio::time::Instant::now()),
                    if idle_since.is_some()
                        && !resume_state.voice_active.live()
                        && inner.registry.update_pending(harness_id)
                        && !background_busy
                        && !turn.background_live()
                        && (live_subagents.is_empty()
                            || last_subagent_activity.is_none_or(|at| at.elapsed() >= subagent_silence)) =>
                {
                    if let Some(token) = lock(&inner.runs)
                        .get(&chat_id)
                        .filter(|h| h.run_id == run_id)
                        .map(|h| h.interrupt_token.clone())
                    {
                        token.cancel();
                    }
                    break SessionStatus::Idle;
                }
                // Idle reaper (zeron SESSION_IDLE_MS): a parked persistent session
                // nobody returned to within its window releases its child. The turn
                // was finalized at Done, so this end is clean — no aborted stamp.
                // A live background subagent is somebody still using the child:
                // the window counts from its last activity, and stretches to
                // `subagent_silence` while its sink is open.
                // Someone opened or left a transcript: work the window out again.
                Ok(()) = viewers_changed.changed(), if idle_since.is_some() => {
                    continue;
                }
                _ = tokio::time::sleep_until(
                    {
                        let (watched, left_at) = inner.view_state(&chat_id);
                        let window = if !live_subagents.is_empty() {
                            subagent_silence
                        } else if watched {
                            session_idle
                        } else {
                            unwatched_idle
                        };
                        let base = idle_since.map(|at| {
                            let mut from = at.max(last_subagent_activity.unwrap_or(at));
                            // Left alone: from when the last viewer left.
                            if !watched
                                && live_subagents.is_empty()
                                && let Some(left) = left_at
                            {
                                from = from.max(left);
                            }
                            from + window
                        });
                        match (base, reap_deferred_until) {
                            (Some(base), Some(deferred)) => base.max(deferred),
                            (base, deferred) => base.or(deferred).unwrap_or_else(tokio::time::Instant::now),
                        }
                    }
                ), if idle_since.is_some() && !background_busy && !resume_state.voice_active.live() => {
                    // A call that began after this wait was armed holds it off.
                    if resume_state.voice_active.live() {
                        continue;
                    }
                    // The driver's own report of background work (Claude's
                    // background agents and shells) is authoritative — it
                    // lists every task the process still runs — so it holds
                    // the runtime for as long as that work lives.
                    if turn.background_live() {
                        tracing::info!(chat = %chat_id, "idle reaper deferred: the agent reports background work");
                        reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                        held_for_background = true;
                        continue;
                    }
                    if std::mem::take(&mut held_for_background) {
                        // The work just ended: a full idle window from here.
                        reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                        continue;
                    }
                    // Anything else still pending in this runtime holds it
                    // too: the agent said it waits on work, it scheduled a
                    // wake-up or a cron, or a question waits on the person.
                    // Checked again a full window later.
                    let scheduled = self_scheduled.pending(tokio::time::Instant::now());
                    let held = if wait.is_some() {
                        Some("the agent waits on background work")
                    } else if scheduled.is_some() {
                        scheduled
                    } else if inner.awaiting_input(&chat_id) {
                        Some("a question waits on the person")
                    } else {
                        None
                    };
                    if let Some(why) = held {
                        tracing::info!(chat = %chat_id, why, "idle reaper deferred");
                        reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                        continue;
                    }
                    // Belt and braces, trusting no report of the agent's:
                    // a child of its process that isn't one of its MCP
                    // servers (a background shell, a dev server) holds it.
                    if let Some(pid) = turn.agent_pid() {
                        // (Unreadable: nothing added, and its servers hold.)
                        if let Some(reading) = configured_servers.take() {
                            known_servers.extend(reading.await.unwrap_or_default());
                        }
                        let known = known_servers.clone();
                        let lingering = tokio::task::spawn_blocking(move || {
                            zeron_harness::process::unexpected_descendants(pid, &known)
                        })
                        .await
                        .unwrap_or_else(|_| vec!["(the check failed)".to_owned()]);
                        if !lingering.is_empty() {
                            tracing::info!(
                                chat = %chat_id,
                                ?lingering,
                                "idle reaper deferred: the agent's process runs children it didn't report"
                            );
                            reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                            continue;
                        }
                    }
                    tracing::info!(
                        chat = %chat_id,
                        live_subagents = live_subagents.len(),
                        "reaping idle persistent session"
                    );
                    if let Some(token) = lock(&inner.runs)
                        .get(&chat_id)
                        .filter(|h| h.run_id == run_id)
                        .map(|h| h.interrupt_token.clone())
                    {
                        token.cancel();
                    }
                    break SessionStatus::Idle;
                }
                // Engine-made events are final: a `show_image` image is
                // already in uploads, outside the generated-image intake root.
                Some(event) = engine_rx.recv() => {
                    prepared_events.push_back(event);
                    continue;
                }
                next = stream.next() => match next {
                    Some(Ok(event)) => {
                        let started = matches!(event, AgentEvent::SessionStarted { .. });
                        crate::wake_trace::note_agent_event(started);
                        // The agent's first output: its chat's title may start.
                        // (Not its startup's reports: the session, its usage
                        // and its commands come before its request.)
                        let report = started
                            || matches!(
                                event,
                                AgentEvent::ContextUsage { .. }
                                    | AgentEvent::PlanUsage { .. }
                                    | AgentEvent::Usage { .. }
                                    | AgentEvent::AvailableCommands { .. }
                                    | AgentEvent::MemoryFolder { .. }
                                    | AgentEvent::Goal { .. }
                            );
                        if !report && let Some(mut title) = title.take() {
                            title.fire();
                        }
                        event
                    }
                    // A stream error while PARKED is a post-turn child death —
                    // the turn was already finalized, so the run ends clean
                    // instead of stamping a completed session Errored.
                    Some(Err(err)) if idle_since.is_some() => {
                        tracing::warn!(chat = %chat_id, error = %err, "parked session child died; ending clean");
                        break SessionStatus::Idle;
                    }
                    Some(Err(err)) => AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: Some(err.to_string()),
                        session_id: None,
                    },
                    None if interrupted => AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        result: None,
                        error: None,
                        session_id: None,
                    },
                    // Stream end while PARKED idle: a per-turn adapter closing
                    // after its final Done — a clean end, not a crash (the turn
                    // was already finalized). Persistent adapters keep the
                    // stream open and never hit this.
                    None if idle_since.is_some() => break SessionStatus::Idle,
                    None => AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: Some("harness stream ended without Done".into()),
                        session_id: None,
                    },
                },
                _ = dispatch_wake.notified() => {
                    // Event-driven wakeup whenever an authenticated CLI
                    // dispatch lands (even while parked between turns): drain
                    // immediately and redact both live folds and any earlier
                    // committed parent/subagent transcript docs.
                    let dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                    if !dispatches.is_empty() {
                        let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                            .values_mut()
                            .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                            .chain(
                                pending_frozen_subagents
                                    .iter_mut()
                                    .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                            )
                            .collect();
                        let obs = exec_correlator.observe_dispatches(
                            dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        );
                        redact_committed_docs(
                            &inner,
                            &chat_id,
                            doc_ref,
                            &frozen_subagent_docs,
                            &obs.redact_committed,
                        );
                        flush_dirty_pending_subagents(
                            &mut pending_frozen_subagents,
                            &inner,
                            &chat_id,
                            &device_id,
                            &frozen_subagent_docs,
                        );
                        if obs.mutated_current && !dirty {
                            dirty = true;
                            flush_at = next_commit(last_flush);
                        }
                    }
                    continue;
                }
                _ = tokio::time::sleep_until(flush_at), if dirty || subagents.values().any(|s| s.dirty) => {
                    #[cfg(test)]
                    FLUSH_TICKS.with(|t| t.set(t.get() + 1));
                    // Drain any authenticated CLI dispatches before committing
                    // mid-turn state so opaque CLI executions never flush
                    // unredacted to the transcript doc.
                    {
                        let dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                        if !dispatches.is_empty() {
                            let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                                .values_mut()
                                .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                                .chain(
                                    pending_frozen_subagents
                                        .iter_mut()
                                        .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                                )
                                .collect();
                            let obs = exec_correlator.observe_dispatches(
                                dispatches,
                                &mut folded,
                                &mut sub_folds,
                                &inner.journal,
                                &chat_id,
                            );
                            redact_committed_docs(
                                &inner,
                                &chat_id,
                                doc_ref,
                                &frozen_subagent_docs,
                                &obs.redact_committed,
                            );
                            flush_dirty_pending_subagents(
                                &mut pending_frozen_subagents,
                                &inner,
                                &chat_id,
                                &device_id,
                                &frozen_subagent_docs,
                            );
                            if obs.mutated_current {
                                dirty = true;
                            }
                        }
                    }
                    // Coalesced STREAM_COMMIT_MS tick: one doc commit per window
                    // (parent + any dirty subagent docs). For CLI-enabled runs,
                    // withhold raw unresolved `Exec` fields until turn settlement.
                    last_flush = Some(tokio::time::Instant::now());
                    if dirty {
                        tracing::debug!(target: "first_word", chat = %chat_id, "segment commit");
                        if let Err(err) = sync_segment(
                            doc_ref,
                            &mut writer,
                            &entry_id,
                            &device_id,
                            segment_started,
                            &folded,
                            cli_grant_active,
                        ) {
                            tracing::warn!(chat = %chat_id, error = %err, "segment sync failed");
                        }
                        dirty = false;
                    }
                    for sink in subagents.values_mut() {
                        sink.flush(&device_id, cli_grant_active);
                    }
                    // The journal keeps up with the transcript it backs.
                    inner.journal.flush(&chat_id);
                    continue;
                }
                // Turn-quiesce watchdog (see the knob above). Armed only when the
                // fold says nothing is in flight: an unresolved tool part is a
                // command still running (legitimately silent for minutes — the
                // rejected stall-timeout case), an unresolved input part is a
                // question awaiting the user. The live-plan chip is exempt from
                // the tool check: it is a singleton that never resolves. An EMPTY
                // fold still arms — a Steered boundary that no output ever
                // follows is one of the wedge shapes — it just parks without
                // writing a segment (an empty finalize would leave a stub entry).
                _ = tokio::time::sleep_until({
                    let mut window = quiesce_after.unwrap_or_default();
                    if self_continued_turn && let Some(short) = self_quiesce_after {
                        window = window.min(short);
                    }
                    last_stream_activity + window
                }), if quiesce_after.is_some()
                    && (self_continued_turn || !authoritative_prompt_end)
                    && idle_since.is_none()
                    && !interrupted
                    && steerable
                    && !folded.iter().any(|p| match p {
                        MessagePart::Tool { id, resolved: false, .. } => {
                            id != zeron_proto::LIVE_PLAN_TOOL_ID
                        }
                        MessagePart::Input { request_id, resolved: false, .. } => !lock(&inner.runs)
                            .get(&chat_id)
                            .is_some_and(|h| lock(&h.lapsed_inputs).contains_key(request_id)),
                        _ => false,
                    }) =>
                {
                    tracing::warn!(
                        chat = %chat_id,
                        quiet_ms = quiesce_after.unwrap_or_default().as_millis() as u64,
                        "turn quiesced: stream silent after completed output with no \
                         turn-end; parking (suspected missing harness Done)"
                    );
                    // Some adapters close a completed response through this
                    // engine watchdog instead of a native Done. Preserve that
                    // completion notice, but never notify for an empty boundary
                    // or while an accepted steer still awaits delivery.
                    let completed_turn = ((!folded.is_empty() || writer.is_some())
                        && !inner.has_pending_steers(&chat_id, &run_id)
                        && !inner.continues_with_sent_message(&chat_id))
                        .then(|| entry_id.clone());
                    {
                        let final_dispatches =
                            inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                        let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                            .values_mut()
                            .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                            .chain(
                                pending_frozen_subagents
                                    .iter_mut()
                                    .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                            )
                            .collect();
                        let obs = exec_correlator.observe_dispatches(
                            final_dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        );
                        redact_committed_docs(
                            &inner,
                            &chat_id,
                            doc_ref,
                            &frozen_subagent_docs,
                            &obs.redact_committed,
                        );
                        flush_dirty_pending_subagents(
                            &mut pending_frozen_subagents,
                            &inner,
                            &chat_id,
                            &device_id,
                            &frozen_subagent_docs,
                        );
                    }
                    if !folded.is_empty() || writer.is_some() {
                        inner.bind_tool_parts(&chat_id, &run_id, &mut folded);
                        match finish_segment(
                            doc_ref,
                            writer.take(),
                            &entry_id,
                            &device_id,
                            segment_started,
                            &folded,
                            MessageStatus::Complete,
                            cli_grant_active,
                        ) {
                            Ok(Some(withheld)) => withheld_parent_segments.push(withheld),
                            Ok(None) => {}
                            Err(err) => {
                                tracing::warn!(chat = %chat_id, error = %err, "quiesce segment finish failed");
                            }
                        }
                        inner.note_reply(&chat_id, &folded_text(&folded));
                    }
                    // Keep both parent withheld segments, `pending_frozen_subagents`,
                    // and unresolved journal release decisions pending while the
                    // run's CLI grant stays live; final unwithheld reveal and
                    // `Allowed` decisions happen once the grant drops at teardown.
                    exec_correlator.finalize_turn(&inner.journal, &chat_id, cli_grant_active);
                    folded.clear();
                    dirty = false;
                    entry_id = new_id();
                    segment_started = now_ms();
                    record_session_stats(doc_ref, &chat_id, pricing, resumed_from.as_deref(), clock.settle(std::time::Instant::now()));
                    idle_since = Some(tokio::time::Instant::now());
                    reap_deferred_until = None;
                    self_continued_turn = false;
                    inner.set_status_with_completion(
                        &chat_id,
                        parked_status(&live_subagents),
                        false,
                        completed_turn,
                        !live_subagents.is_empty(),
                        Some(DoneStatus::Completed),
                    );
                    inner.computer_turn_ended(&chat_id, run_computer.end_turn());
                    continue;
                }
            };

            prepared_events.extend(
                inner
                    .prepare_generated_image(&chat_id, raw_event, &mut seen_images)
                    .await,
            );
            let Some(event) = prepared_events.pop_front() else {
                continue;
            };
            event
        };
        // Scheduled wake-ups and session crons live in the agent's process.
        self_scheduled.observe(&event, tokio::time::Instant::now());

        // ── subagent routing ───────────────────────────────────────────
        // Tagged events NEVER fold into the parent transcript: they stream
        // into the subagent's own doc, and the parent keeps only the spawn
        // chip (ref + status + one-line tail) — refreshed through the live
        // fold while its segment still streams, else stamped in place (the
        // eager-done norm: the chip's entry finished before the background
        // subagent spoke). Handled BEFORE the parked gate so a parked
        // session's background traffic still reaches the subagent doc
        // without un-parking the chat.
        if let AgentEvent::Subagent {
            parent_tool_use_id,
            event: sub_event,
        } = &event
        {
            let sub_exec_key = exec_correlator.key_for_event(&chat_id, &event);
            inner.publish_with_execution_key(&chat_id, &event, sub_exec_key.as_deref());
            last_subagent_activity = Some(tokio::time::Instant::now());
            if let AgentEvent::ToolCall { id, call } = sub_event.as_ref()
                && let Some(model) = call.subagent_model()
            {
                spawn_models.insert(id.clone(), model.to_owned());
            }
            // Background subagents can outlive the turn and be the only
            // traffic for minutes: keep the row (and its count) inside the
            // UI's staleness window while any is live.
            if !subagents.is_empty() {
                inner.touch_session(&chat_id);
            }
            let is_steer = matches!(
                sub_event.as_ref(),
                AgentEvent::UserMessage { .. } | AgentEvent::Steered { .. }
            );
            if is_steer && opened_subagents.contains(parent_tool_use_id) {
                settled_subagents.remove(parent_tool_use_id);
                if !subagents.contains_key(parent_tool_use_id)
                    && let Some(pos) = pending_frozen_subagents
                        .iter()
                        .position(|p| p.parent_tool_use_id == *parent_tool_use_id)
                {
                    let pending_sub = pending_frozen_subagents.remove(pos);
                    subagents.insert(parent_tool_use_id.clone(), pending_sub.sink);
                }
            } else if settled_subagents.contains(parent_tool_use_id)
                && !subagents.contains_key(parent_tool_use_id)
            {
                // Straggler after the freeze: chip-only silence (the old
                // pre-viz behavior), never a reopened doc.
                continue;
            }
            let sub_id = subagent_doc_id(&chat_id, parent_tool_use_id);
            let chip_streaming = folded
                .iter()
                .any(|p| matches!(p, MessagePart::Tool { id, .. } if id == parent_tool_use_id));
            let sink_known = subagents.contains_key(parent_tool_use_id);
            // A Done with NO sink (a subagent that never streamed — codex
            // turn ends can beat registration) is chip-only: minting a doc
            // just to freeze it empty helps no one, and stamping the ref
            // would link the chip to that never-created doc (an empty tab
            // on click). A bare usage report is the same: the fold ignores
            // it, so a sink minted for it would be a phantom that also held
            // the session Working (below) with no Done ever coming.
            let done_only = !sink_known
                && matches!(
                    sub_event.as_ref(),
                    AgentEvent::Done { .. } | AgentEvent::ContextUsage { .. }
                );
            let opens_sink =
                !sink_known && !done_only && !foreign_subagents.contains(parent_tool_use_id) && {
                    let spawn = is_chat_spawn(parent_tool_use_id, &folded, doc_ref, &subagents);
                    if !spawn {
                        foreign_subagents.insert(parent_tool_use_id.clone());
                    }
                    spawn
                };
            if chip_streaming {
                if !sink_known && !done_only {
                    for p in folded.iter_mut() {
                        if let MessagePart::Tool {
                            id,
                            call,
                            subagent_ref,
                            ..
                        } = p
                            && id == parent_tool_use_id
                            // Genus gate: a subagent ref may only ever bind
                            // to a SPAWN call — mis-keyed tagged traffic
                            // must not turn an ordinary chip into a spawn
                            // link (empty tab on click).
                            && call.is_subagent_spawn()
                        {
                            *subagent_ref = Some(sub_id.clone());
                        }
                    }
                }
                zeron_doc::fold_event_into_parts(&mut folded, &event);
                if folded.iter().any(|p| {
                    matches!(
                        p,
                        MessagePart::Tool {
                            id,
                            subagent_ref: Some(_),
                            subagent_status: Some(zeron_doc::SubagentStatus::Running),
                            ..
                        } if id == parent_tool_use_id
                    )
                }) {
                    running_chips.insert(parent_tool_use_id.clone());
                } else {
                    running_chips.remove(parent_tool_use_id);
                }
                if !dirty {
                    dirty = true;
                    flush_at = next_commit(last_flush);
                }
            }
            // Open the sink lazily; an open failure degrades to chip-only.
            if opens_sink {
                let opened = inner.doc_host().and_then(|host| match host.open(&sub_id) {
                    Ok(handle) => Some(handle.writer()),
                    Err(err) => {
                        tracing::warn!(doc = %sub_id, error = %err, "subagent doc open failed (chip-only)");
                        None
                    }
                });
                if let Some(sub_doc) = opened {
                    opened_subagents.insert(parent_tool_use_id.clone());
                    subagents.insert(
                        parent_tool_use_id.clone(),
                        SubagentSink {
                            doc_id: sub_id.clone(),
                            doc: sub_doc,
                            entry_id: new_id(),
                            started_at: now_ms(),
                            entry_index: None,
                            written: Vec::new(),
                            folded: Vec::new(),
                            withheld_segments: Vec::new(),
                            dirty: false,
                        },
                    );
                    if !chip_streaming
                        && stamp_subagent_chip(
                            doc_ref,
                            &mut subagents,
                            &mut chip_owners,
                            inner.doc_host().as_ref(),
                            parent_tool_use_id,
                            Some(&sub_id),
                            "running",
                        )
                    {
                        running_chips.insert(parent_tool_use_id.clone());
                    }
                }
            }
            let done = matches!(sub_event.as_ref(), AgentEvent::Done { .. });
            if done {
                settled_subagents.insert(parent_tool_use_id.clone());
                // The idle clock restarts at the last settle, not the parent's
                // Done hours ago, so the wake turn that reports it can stream.
                if live_subagents.remove(parent_tool_use_id)
                    && live_subagents.is_empty()
                    && idle_since.is_some()
                {
                    idle_since = Some(tokio::time::Instant::now());
                }
                if !chip_streaming {
                    // A resumed run can finish an older chip without ever
                    // opening a sink. The chip's lifecycle is independent of
                    // whether this run received transcript content.
                    if let Some(status) = subagent_chip_update(sub_event) {
                        stamp_subagent_chip(
                            doc_ref,
                            &mut subagents,
                            &mut chip_owners,
                            inner.doc_host().as_ref(),
                            parent_tool_use_id,
                            None,
                            status,
                        );
                    }
                    running_chips.remove(parent_tool_use_id);
                }
            } else if !matches!(
                sub_event.as_ref(),
                // The seeded spawn prompt (a UserMessage) arrives even for a
                // spawn that is refused and never settles; only the agent's
                // own output proves it is running.
                AgentEvent::ContextUsage { .. } | AgentEvent::UserMessage { .. }
            ) {
                live_subagents.insert(parent_tool_use_id.clone());
            }
            let mut models: Vec<String> = running_chips
                .iter()
                .filter_map(|id| spawn_models.get(id).cloned())
                .collect();
            models.sort();
            inner.set_running_subagents(&chat_id, running_chips.len(), models);
            if !dirty
                && flush_at <= tokio::time::Instant::now()
                && subagents.values().any(|s| s.dirty)
            {
                flush_at = tokio::time::Instant::now()
                    + std::time::Duration::from_millis(STREAM_COMMIT_MS);
            }
            if let Some(sink) = subagents.get_mut(parent_tool_use_id) {
                if let AgentEvent::UserMessage { text } = sub_event.as_ref() {
                    // A steer splits ENTRIES, not parts — handled at the
                    // sink level (the fold ignores UserMessage).
                    let id = lock(&inner.relays)
                        .delivered(&chat_id, parent_tool_use_id)
                        .map(|r| zeron_proto::agent_messages::relay_entry_id(&r.row));
                    sink.push_user(&device_id, text, id, MessageStatus::Complete, cli_grant_active);
                    continue;
                }
                if let AgentEvent::ContextUsage { tokens, window } = sub_event.as_ref() {
                    if let Err(err) = sink.doc.update_context_usage(*tokens, *window) {
                        tracing::warn!(doc = %sink.doc_id, error = %err, "subagent usage write failed");
                    }
                    continue;
                }
                let was_clean = !sink.dirty;
                zeron_doc::fold_event_into_parts(&mut sink.folded, sub_event);
                if let Some(ref key) = sub_exec_key {
                    let mut inner_ev = sub_event.as_ref();
                    while let AgentEvent::Subagent { event: child, .. } = inner_ev {
                        inner_ev = child;
                    }
                    if let AgentEvent::ToolCall { id, .. } | AgentEvent::ToolResult { id, .. } =
                        inner_ev
                    {
                        stamp_execution_key(&mut sink.folded, id, key);
                    }
                }
                exec_correlator.on_subagent_event(
                    &sink.doc_id,
                    sub_event,
                    sub_exec_key.as_deref(),
                    cli_grant_active,
                    &mut sink.folded,
                    &inner.journal,
                    &chat_id,
                );
                sink.dirty = true;
                // A sink waking on its own must arm the same commit window
                // the parent's dirty flag does — `flush_at` is otherwise only
                // rescheduled on the parent's flip, so a past deadline would
                // fire the commit branch on every event instead of once per
                // STREAM_COMMIT_MS window.
                if was_clean && !dirty && flush_at <= tokio::time::Instant::now() {
                    flush_at = next_commit(last_flush);
                }
            }
            // Drain any authenticated CLI dispatches BEFORE a finishing
            // subagent commits & freezes its transcript doc/sidecar so an
            // opaque CLI wrapper inside a subagent is always suppressed first.
            {
                let sub_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                if !sub_dispatches.is_empty() {
                    let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                        .values_mut()
                        .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                        .chain(
                            pending_frozen_subagents
                                .iter_mut()
                                .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                        )
                        .collect();
                    let obs = exec_correlator.observe_dispatches(
                        sub_dispatches,
                        &mut folded,
                        &mut sub_folds,
                        &inner.journal,
                        &chat_id,
                    );
                    redact_committed_docs(
                        &inner,
                        &chat_id,
                        doc_ref,
                        &frozen_subagent_docs,
                        &obs.redact_committed,
                    );
                    flush_dirty_pending_subagents(
                        &mut pending_frozen_subagents,
                        &inner,
                        &chat_id,
                        &device_id,
                        &frozen_subagent_docs,
                    );
                    if obs.mutated_current && !dirty {
                        dirty = true;
                        flush_at = next_commit(last_flush);
                    }
                }
            }
            if done && subagents.contains_key(parent_tool_use_id) {
                let status = match sub_event.as_ref() {
                    AgentEvent::Done {
                        status: DoneStatus::Errored,
                        ..
                    } => MessageStatus::Complete,
                    AgentEvent::Done {
                        status: DoneStatus::Interrupted,
                        ..
                    } => MessageStatus::Aborted,
                    _ => MessageStatus::Complete,
                };
                let mut sink = subagents.remove(parent_tool_use_id).expect("checked");
                if cli_grant_active && sink.has_unresolved_execs() {
                    // While the run's CLI grant is live, withhold sensitive
                    // fields of unresolved `Exec`s from BOTH the live doc and
                    // the initial R2 sidecar upload (a later correction cannot
                    // retract an earlier read). Keep the sink queued until the
                    // grant drops at run teardown to publish the final state.
                    let doc_id = sink.doc_id.clone();
                    if let Some(json) = sink.flush_withheld_snapshot(&device_id, status)
                        && let Some(host) = inner.doc_host()
                    {
                        frozen_subagent_docs.insert(doc_id.clone());
                        host.upload_tool_sidecar(
                            &chat_id,
                            zeron_doc::SidecarPayload {
                                part_id: doc_id,
                                output: Some(json),
                                diff: None,
                            },
                        );
                    }
                    pending_frozen_subagents.push(PendingSubagentFreeze {
                        parent_tool_use_id: parent_tool_use_id.clone(),
                        sink,
                        status,
                    });
                } else {
                    let doc_id = sink.doc_id.clone();
                    // FREEZE: the finished transcript uploads as a static R2
                    // blob (`blob/{chatId}/{subDocId}`) so viewers of
                    // finished subagents never wake the doc's room; dropping
                    // the sink unpins the doc for the LRU and the room
                    // idles. The live doc remains the fallback.
                    if let Some(json) = sink.finish(&device_id, status, false)
                        && let Some(host) = inner.doc_host()
                    {
                        frozen_subagent_docs.insert(doc_id.clone());
                        host.upload_tool_sidecar(
                            &chat_id,
                            zeron_doc::SidecarPayload {
                                part_id: doc_id,
                                output: Some(json),
                                diff: None,
                            },
                        );
                    }
                }
            }
            // A parked session with a live subagent is still working: the
            // sidebar dot follows the sinks, not the parent turn. Held until
            // the last tagged Done (or the run ending).
            if idle_since.is_some() && wait.is_none() {
                let want = parked_status(&live_subagents);
                if lock(&inner.statuses).get(&chat_id).map(|s| s.status) != Some(want) {
                    inner.set_status_with_completion(
                        &chat_id,
                        want,
                        false,
                        None,
                        !live_subagents.is_empty(),
                        None,
                    );
                }
            }
            continue;
        }

        // Any stream activity proves the run is alive — keep the session's
        // freshness inside the UI's 45s staleness window (throttled), and
        // push the quiesce watchdog's window out.
        inner.touch_session(&chat_id);
        last_stream_activity = tokio::time::Instant::now();
        if let AgentEvent::MemoryFolder { path, config } = &event {
            let mut folders = lock(&inner.memory_folders);
            match path {
                Some(path) => folders.insert(chat_id.to_string(), (path.clone(), config.clone())),
                None => folders.remove(&chat_id[..]),
            };
            drop(folders);
            inner.publish(&chat_id, &event);
            continue;
        }
        if let AgentEvent::Goal { reading } = &event {
            SessionsEngine {
                inner: inner.clone(),
            }
            .apply_goal(&chat_id, reading);
            continue;
        }
        if matches!(event, AgentEvent::SessionStarted { .. }) {
            lock(&inner.memory_folders).remove(&chat_id[..]);
        }
        if let AgentEvent::BackgroundTasks { tasks } = &event {
            let was_busy = std::mem::replace(&mut background_busy, !tasks.is_empty());
            if was_busy && !background_busy && idle_since.is_some() {
                idle_since = Some(tokio::time::Instant::now());
            }
            listed_tasks = tasks.clone();
            let processes = background_processes.borrow().clone();
            inner.set_background_tasks(&chat_id, joined_background(processes, &listed_tasks));
            continue;
        }
        if let AgentEvent::Compacting { active } = &event {
            if *active {
                compacting_since = Some(std::time::Instant::now());
            }
            // A compaction can begin after a stray Done parked the session
            // (2026-09-22); the gate below would hold it Idle throughout.
            if *active && idle_since.take().is_some() {
                entry_id = new_id();
                segment_started = now_ms();
                clock.start(false, std::time::Instant::now());
                inner.set_working_compacting(&chat_id);
            } else {
                inner.set_compacting(&chat_id, *active);
            }
            continue;
        }
        if let AgentEvent::Compacted {
            pre_tokens,
            post_tokens,
        } = &event
        {
            inner.set_compacting(&chat_id, false);
            inner.publish(&chat_id, &event);
            if !folded.is_empty() || writer.is_some() {
                inner.bind_tool_parts(&chat_id, &run_id, &mut folded);
                match finish_segment(
                    doc_ref,
                    writer.take(),
                    &entry_id,
                    &device_id,
                    segment_started,
                    &folded,
                    MessageStatus::Complete,
                    cli_grant_active,
                ) {
                    Ok(Some(withheld)) => withheld_parent_segments.push(withheld),
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(chat = %chat_id, error = %err, "segment finish failed");
                    }
                }
                inner.note_reply(&chat_id, &folded_text(&folded));
                folded.clear();
                dirty = false;
                entry_id = new_id();
                segment_started = now_ms();
                if clock.is_active() {
                    let now = std::time::Instant::now();
                    record_session_stats(
                        doc_ref,
                        &chat_id,
                        pricing,
                        resumed_from.as_deref(),
                        clock.settle(now),
                    );
                    clock.start(false, now);
                }
            }
            let note = queued_compaction(&inner, &chat_id, &run_id)
                .and_then(|queued| {
                    let mut queued = lock(&queued);
                    let queued = queued.as_mut().filter(|queued| queued.started)?;
                    queued.compacted = Some((*pre_tokens, *post_tokens));
                    Some(queued.note.clone())
                })
                .unwrap_or(CompactionNote {
                    label: COMPACTED_WINDOW_NOTE,
                    started: compacting_since,
                    focus: None,
                });
            compacting_since = None;
            inner.owe_compacted_note(&chat_id, harness.id(), note.focus.as_deref());
            match record_compaction(doc_ref, &device_id, &note, *pre_tokens, *post_tokens) {
                Ok(written) => attach_compaction_summary(&inner, &harness, &chat_id, written),
                Err(err) => {
                    tracing::warn!(chat = %chat_id, error = %err, "compaction note write failed")
                }
            }
            continue;
        }
        // The engine's input bridge is the sole authority on input requests:
        // it mints the id and parks the resolver BEFORE emitting the event,
        // so a legitimate id is always pending here. A harness emitting its
        // own copy (a different id no resolver knows) would fold an
        // unanswerable twin chip into the doc — and answering the twin would
        // never resume the run. Dropped BEFORE the parked gate below: letting
        // it un-park the session and then dropping it would disarm the idle
        // reaper with no turn running (a leaked child no reap ever ends).
        if let AgentEvent::InputRequested { request_id, .. } = &event {
            let pending = lock(&inner.runs)
                .get(&chat_id)
                .map(|h| (h.pending_inputs.clone(), h.auto_answered.clone()));
            let known = pending.is_some_and(|(p, auto)| {
                lock(&p).contains_key(request_id) || lock(&auto).contains(request_id)
            });
            if !known {
                tracing::warn!(
                    chat = %chat_id,
                    request = %request_id,
                    "dropping harness-emitted InputRequested (unknown id; \
                     the engine input bridge owns this lifecycle)"
                );
                continue;
            }
        }
        // The subscription's usage, reported mid-run: it belongs to the account
        // the run started with, never to the transcript or the turn.
        if let AgentEvent::PlanUsage {
            windows,
            plan_label,
        } = &event
        {
            let credential = lock(&inner.runs)
                .get(&chat_id)
                .and_then(|h| h.credential.clone());
            if let Some(credential) = credential {
                inner
                    .registry
                    .record_plan_usage(harness_id, &credential, windows.clone(), plan_label.clone())
                    .await;
            }
            continue;
        }
        if let AgentEvent::PromptSuggestion { text } = &event {
            if let Some((entry_id, ticket)) = suggestion_for.take()
                && idle_since.is_some()
                && wait.is_none()
                && inner.registry.prediction_settings().enabled
            {
                inner
                    .predictions
                    .offer(&chat_id, ticket, entry_id, text.clone());
            }
            continue;
        }
        // Capacity/occupancy can settle after Done; updating it must not reopen a turn.
        if let AgentEvent::ContextUsage { tokens, window } = &event {
            if let Err(err) = doc_ref.update_context_usage(*tokens, *window) {
                tracing::warn!(%chat_id, error = %err, "context usage write failed");
            }
            if let Some(tokens) = tokens {
                let _ = doc_ref.settle_context_baseline(*tokens);
            }
            continue;
        }
        // PARKED: a steer boundary, a terminal Done, or SELF-CONTINUED OUTPUT
        // re-opens the session; everything else stays gated. The ACP child
        // keeps forwarding `session/update` frames after a turn completes,
        // and they split two ways:
        //
        // - Post-turn NOISE — late tool_call_updates for commands folded in a
        //   prior segment, command refreshes, reasoning heartbeats. Treating
        //   those as "the next turn" re-armed Working with no Done ever
        //   coming (the eternally-running session bug) and folded orphan
        //   parts into a phantom segment. Still dropped.
        // - SELF-CONTINUED WORK — Claude Code re-invokes itself when a
        //   background task finishes (turns no prompt started) and streams
        //   real output for them. Dropping those LOST transcript content
        //   (2026-08-12: "Build finished successfully…" streamed by the
        //   agent, absent from the doc). Fresh text or a genuinely new tool
        //   call resumes the session: new segment, Working, and the turn
        //   settles again via Done — or via the quiesce watchdog, which is
        //   what makes this resume safe where the naive version was not.
        //
        // The RESUME_GATE separates the two by arrival time: a finished
        // turn's tail flush lands within milliseconds of its Done, while a
        // self-continued turn starts a whole new agent round trip (seconds
        // at minimum, minutes in the incident). Inside the gate everything
        // non-boundary stays inert, exactly as before.
        let turn_was_active = idle_since.is_none();
        const RESUME_GATE: std::time::Duration = std::time::Duration::from_secs(1);
        if idle_since.is_some() {
            let self_continued = idle_since
                .is_some_and(|parked_at| parked_at.elapsed() >= RESUME_GATE)
                && (matches!(
                    &event,
                    AgentEvent::TextDelta { text } if !text.is_empty()
                ) || matches!(
                    &event,
                    AgentEvent::ToolCall { id, .. }
                        if id == zeron_proto::LIVE_PLAN_TOOL_ID || !seen_tools.contains(id)
                ));
            if self_continued {
                tracing::info!(
                    chat = %chat_id,
                    "parked session resumed by self-continued agent output"
                );
                idle_since = None;
                wait = None;
                self_continued_turn = true;
                // The park cleared the fold; rotate to a fresh entry and
                // fall through — this event is the new segment's first part.
                entry_id = new_id();
                segment_started = now_ms();
                clock.start(false, std::time::Instant::now());
                run_computer.begin_turn(&current_user_id, last_turn_computer);
                inner.set_status(&chat_id, SessionStatus::Working, true);
            } else {
                match &event {
                    AgentEvent::SessionStarted { .. }
                        if resume_state.idle && !saw_session_started => {}
                    AgentEvent::Steered { .. } => {
                        idle_since = None;
                        // The person wrote: their turn supersedes the wait.
                        wait = None;
                        inner.set_status(&chat_id, SessionStatus::Working, true);
                    }
                    AgentEvent::Done { .. } => {
                        idle_since = None;
                        // A turn ended that never showed itself starting (a
                        // wake turn with nothing to say): the wait is over,
                        // and the end it held back stands.
                        if let Some(parked) = wait.take() {
                            inner.set_waiting(&chat_id, None);
                            inner.set_status_with_completion(
                                &chat_id,
                                parked_status(&live_subagents),
                                false,
                                parked.completed_turn,
                                !live_subagents.is_empty(),
                                parked.outcome,
                            );
                        }
                    }
                    // A question with NO turn behind it (post-turn permission
                    // noise): answer it empty right here. Un-parking into
                    // AwaitingInput would disarm the idle reaper with no Done
                    // ever coming — stranded status, leaked warm child.
                    AgentEvent::InputRequested { request_id, .. } => {
                        let resolver = lock(&inner.runs)
                            .get(&chat_id)
                            .and_then(|h| lock(&h.pending_inputs).remove(request_id));
                        if let Some(input) = resolver {
                            let _ = input.tx.send(Vec::new());
                        }
                        tracing::debug!(chat = %chat_id, "parked session: post-turn input request auto-declined");
                        continue;
                    }
                    // A stale answer settling after its turn already closed:
                    // nothing is running — stay parked.
                    AgentEvent::InputResolved { .. } => continue,
                    _ => continue,
                }
            }
        }
        // Empty reasoning deltas are PURE heartbeats: redacted thinking and
        // tool-input-generation windows stream them with no text. They fold
        // to nothing, so journaling/publishing them is only noise (hundreds
        // per long turn observed) — the touch above already did their job.
        if matches!(&event, AgentEvent::ReasoningDelta { text } if text.is_empty()) {
            if clock.streaming() {
                let now = std::time::Instant::now();
                inner.meter_tokens(&chat_id, now, |meter| meter.stream(now));
            }
            continue;
        }
        let event = match event {
            AgentEvent::Anchor {
                role,
                id,
                entry_id: None,
            } => AgentEvent::Anchor {
                role,
                id,
                entry_id: Some(match role {
                    AnchorRole::User => current_user_id.clone(),
                    AnchorRole::Assistant => entry_id.clone(),
                }),
            },
            event => event,
        };

        // Stale tool echoes: a ToolCall/ToolResult naming an id folded in a
        // PRIOR segment (the fold reset at a steer or park since) belongs to
        // a chip that already rendered in its own entry. Folding the echo
        // would splice a phantom chip into the middle of the current
        // segment's streaming text (the mid-word transcript splits). Dropped;
        // same-segment refreshes still land in place.
        let in_segment = |folded: &[MessagePart], id: &str| {
            folded
                .iter()
                .any(|p| matches!(p, MessagePart::Tool { id: pid, .. } if pid == id))
        };
        match &event {
            // The live plan chip is a deliberate singleton (every update
            // reuses `LIVE_PLAN_TOOL_ID` so the fold refreshes in place):
            // treating its reappearance after a park/steer reset as a stale
            // echo dropped the todo list for the rest of the run — from the
            // first boundary on, plans never rendered again.
            AgentEvent::ToolCall { id, .. } if id == zeron_proto::LIVE_PLAN_TOOL_ID => {}
            AgentEvent::ToolResult { id, .. } if id == zeron_proto::LIVE_PLAN_TOOL_ID => {}
            AgentEvent::ToolCall { id, call } => {
                if !in_segment(&folded, id) && seen_tools.contains(id) {
                    continue;
                }
                seen_tools.insert(id.clone());
                if let Some(model) = call.subagent_model() {
                    spawn_models.insert(id.clone(), model.to_owned());
                }
                // This call may be (or become) a spawn: look again.
                foreign_subagents.remove(id);
            }
            AgentEvent::ToolResult { id, .. }
                if !in_segment(&folded, id) && seen_tools.contains(id) =>
            {
                continue;
            }
            _ => {}
        }
        if let Some(work_trees) = inner.work_trees.get() {
            match &event {
                AgentEvent::ToolCall { call, .. } => {
                    work_trees.note_tool_call(&chat_id, call, false);
                }
                AgentEvent::ToolResult { id, .. } => {
                    let call = folded.iter().find_map(|part| match part {
                        MessagePart::Tool { id: part, call, .. } if part == id => Some(call),
                        _ => None,
                    });
                    if let Some(call) = call {
                        work_trees.note_tool_call(&chat_id, call, true);
                    }
                }
                _ => {}
            }
        }
        match &event {
            AgentEvent::ToolCall { id, .. }
                if id != zeron_proto::LIVE_PLAN_TOOL_ID && !closed_tools.contains(id) =>
            {
                if open_tools.insert(id.clone()) {
                    publish_open(&open_tools);
                }
            }
            AgentEvent::ToolResult { id, .. } => {
                closed_tools.insert(id.clone());
                if open_tools.remove(id) {
                    publish_open(&open_tools);
                }
            }
            AgentEvent::Done { status, .. } => {
                inner.goal_turn_ended(&chat_id, *status);
                let missed = lock(&inner.relays).turn_ended(&chat_id);
                for relay in missed {
                    if let Some(sink) = subagents.get_mut(&relay.spawn) {
                        let id = zeron_proto::agent_messages::relay_entry_id(&relay.row);
                        sink.push_user(
                            &device_id,
                            &relay.text,
                            Some(id),
                            MessageStatus::Aborted,
                            cli_grant_active,
                        );
                    } else if let Some(host) = inner.doc_host() {
                        let frozen = !running_chips.contains(&relay.spawn);
                        host.write_relay_not_sent(
                            &chat_id,
                            &relay.spawn,
                            &relay.row,
                            &relay.text,
                            frozen,
                        );
                    }
                }
                closed_tools.clear();
                if !open_tools.is_empty() {
                    open_tools.clear();
                    publish_open(&open_tools);
                }
            }
            _ => {}
        }
        inner.update_open_tools_wait_state(&chat_id, open_tools.len());

        // Startup-crash retry: a run that dies before ever starting (errored
        // Done, no SessionStarted, nothing streamed) means the AGENT CHILD
        // failed to come up — not that the injected resume id was bad. Since
        // the ACP conversion (2026-08-08) a stale id is handled inside the
        // harness (`session/load` falls back to `session/new`), so the old
        // guess here — tombstone the id, retry fresh — fired only on child
        // startup failures and permanently severed GOOD conversations (user
        // incident 2026-08-13). The id stays; retry ONCE against the same
        // user entry, resume and all, in case the crash was transient. A
        // helper that is down hard fails the retry too and surfaces its
        // crash text (the harness now appends exit status + stderr).
        // The one exception is the provider SAYING the session is gone
        // (`resume_rejected`): resuming it again can only fail again, so the
        // retry starts a fresh session instead.
        if resume_state.resume_injected
            && !resume_state.idle
            && !resume_state.startup_retry
            && !saw_session_started
            && folded.is_empty()
            && !interrupted
            && matches!(
                &event,
                AgentEvent::Done {
                    status: DoneStatus::Errored,
                    ..
                }
            )
            && let Some(retry) = retry_request.take()
        {
            let rejected = matches!(
                &event,
                AgentEvent::Done { error: Some(error), .. } if resume_rejected(error)
            );
            if rejected {
                tracing::warn!(
                    chat = %chat_id,
                    "provider no longer has the resumed session; retrying once in a fresh one"
                );
                inner.reject_resume(&chat_id, resumed_from.as_deref(), harness_id, &run_cwd);
            } else {
                tracing::warn!(
                    chat = %chat_id,
                    "run died before session start; retrying once (resume kept)"
                );
                // The resumed session still holds the revived turn.
                if let Some(revival) = resume_state.revival.clone() {
                    lock(&inner.revivals).insert(chat_id.clone(), revival);
                }
            }
            inner.remove_run(&chat_id, &run_id);
            let engine = SessionsEngine {
                inner: inner.clone(),
            };
            let chat = chat_id.clone();
            let message_id = resume_state.user_message_id.clone();
            let stops_seen = resume_state.stops_seen;
            tokio::spawn(async move {
                // The user entry write inside dispatch is idempotent by
                // message id; `startup_retry` makes this attempt final.
                if let Err(err) = engine
                    .dispatch_with(
                        &chat,
                        harness_id,
                        retry,
                        Some(message_id),
                        true,
                        0,
                        Some(stops_seen),
                    )
                    .await
                {
                    tracing::error!(chat = %chat, error = %err, "startup-crash retry dispatch failed");
                    // No run is coming: leaving the row Working would spin
                    // the session forever with nothing behind it.
                    engine
                        .inner
                        .set_status(&chat, SessionStatus::Errored, false);
                }
            });
            return;
        }

        // A turn the engine's own shutdown cut off says so in its entry, and
        // is marked here for the next boot to pick back up (see
        // `SessionsEngine::shutdown`). A harness whose teardown surfaced an
        // error instead (a broken pipe as its process went) was cut off all
        // the same.
        let event = match event {
            AgentEvent::Done {
                status: status @ (DoneStatus::Interrupted | DoneStatus::Errored),
                result,
                error,
                session_id,
            } if interrupted && turn_was_active && inner.mark_shutdown_cut(&chat_id, &run_id) => {
                if let Some(error) = error.filter(|_| status == DoneStatus::Errored) {
                    tracing::info!(chat = %chat_id, %error, "a turn the shutdown cut off ended with an error");
                }
                AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result,
                    error: Some(SHUTDOWN_NOTE.into()),
                    session_id,
                }
            }
            event => event,
        };

        // A steer boundary splits the assistant entry exactly where the fold resets.
        if let AgentEvent::Steered {
            next_assistant_message_id,
            ..
        } = &event
        {
            inner.publish(&chat_id, &event);
            // A steer boundary means a real prompt owns the turn again — its
            // Done will come; the short self-continued window stands down.
            self_continued_turn = false;
            {
                let final_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                    .values_mut()
                    .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                    .chain(
                        pending_frozen_subagents
                            .iter_mut()
                            .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                    )
                    .collect();
                let obs = exec_correlator.observe_dispatches(
                    final_dispatches,
                    &mut folded,
                    &mut sub_folds,
                    &inner.journal,
                    &chat_id,
                );
                redact_committed_docs(
                    &inner,
                    &chat_id,
                    doc_ref,
                    &frozen_subagent_docs,
                    &obs.redact_committed,
                );
                flush_dirty_pending_subagents(
                    &mut pending_frozen_subagents,
                    &inner,
                    &chat_id,
                    &device_id,
                    &frozen_subagent_docs,
                );
            }
            inner.bind_tool_parts(&chat_id, &run_id, &mut folded);
            match finish_segment(
                doc_ref,
                writer.take(),
                &entry_id,
                &device_id,
                segment_started,
                &folded,
                MessageStatus::Complete,
                cli_grant_active,
            ) {
                Ok(Some(withheld)) => withheld_parent_segments.push(withheld),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(chat = %chat_id, error = %err, "segment finish failed");
                }
            }
            inner.note_reply(&chat_id, &folded_text(&folded));
            exec_correlator.finalize_turn(&inner.journal, &chat_id, cli_grant_active);
            folded.clear();
            dirty = false;
            entry_id = next_assistant_message_id.clone().unwrap_or_else(new_id);
            segment_started = now_ms();
            let now = std::time::Instant::now();
            record_session_stats(
                doc_ref,
                &chat_id,
                pricing,
                resumed_from.as_deref(),
                clock.settle(now),
            );
            clock.start(true, now);
            // The elapsed timer is per user message, not per child process: a
            // steer boundary restarts it (matches the parked-resume path and
            // the composer's optimistic overlay, which already reads 0:00).
            inner.set_status(&chat_id, SessionStatus::Working, true);
            let compaction_started =
                queued_compaction(&inner, &chat_id, &run_id).is_some_and(|queued| {
                    let mut queued = lock(&queued);
                    match queued.take() {
                        Some(mut compaction) if !compaction.started => {
                            compaction.started = true;
                            *queued = Some(compaction);
                            true
                        }
                        Some(compaction) => {
                            compaction.finish(None, None);
                            false
                        }
                        None => false,
                    }
                });
            // The boundary confirms delivery of the oldest accepted steer —
            // retire its at-least-once ledger entry.
            let steer = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id && !compaction_started)
                .and_then(|h| lock(&h.routed_steers).pop_front());
            if let Some(steer) = steer {
                // Consumed: a steer carrying the fork history delivered it to
                // this runtime's provider session.
                if steer.fork_history
                    && let Some(session) = lock(&inner.harness_sessions)
                        .get(&chat_id)
                        .map(|known| known.session_id.clone())
                        .filter(|id| !id.is_empty())
                {
                    let _ = doc.set_fork_history_session(&session);
                }
                let previous = run_computer.turn().map(|turn| turn.id);
                run_computer.begin_turn(&steer.message_id, steer.computer_control);
                last_turn_computer = steer.computer_control;
                if previous.as_deref() != Some(steer.message_id.as_str()) {
                    inner.computer_turn_ended(&chat_id, previous);
                }
                current_user_id = steer.message_id;
            }
            continue;
        }

        match &event {
            AgentEvent::SessionStarted {
                session_id, cwd, ..
            } => {
                saw_session_started = true;
                // The event's own cwd (where the harness actually created the
                // session) scopes the stored id, not the request's.
                inner.remember_harness_session(&chat_id, session_id, cwd, harness_id);
                note_fork_history_session(&doc, carried_history, session_id);
                // An idle start's fresh session has seen nothing yet.
                if !resume_state.idle {
                    Inner::note_provider_session(
                        &doc,
                        harness_id,
                        session_id,
                        cwd,
                        Some(&resume_state.user_message_id),
                    );
                }
                run_session = Some((session_id.clone(), cwd.clone()));
            }
            AgentEvent::Done {
                session_id: Some(session_id),
                ..
            } => {
                inner.remember_harness_session(&chat_id, session_id, &run_cwd, harness_id);
                note_fork_history_session(&doc, carried_history, session_id);
                let cwd = run_session
                    .take()
                    .filter(|(started, _)| started == session_id)
                    .map_or_else(|| run_cwd.clone(), |(_, cwd)| cwd);
                run_session = Some((session_id.clone(), cwd));
            }
            AgentEvent::InputRequested {
                request_id,
                questions,
            } => {
                // Known-id guaranteed: the unknown-id twin was dropped above,
                // before the parked gate. One the Auto check allowed asks no one.
                let by_auto = lock(&inner.runs)
                    .get(&chat_id)
                    .is_some_and(|h| lock(&h.auto_answered).contains(request_id));
                if asks_person(questions) && !by_auto {
                    inner.set_status(&chat_id, SessionStatus::AwaitingInput, false);
                    if !questions.iter().any(UserInputQuestion::is_computer)
                        && let Some(host) = inner.doc_host()
                    {
                        host.offer_input_wakes(&chat_id, request_id, questions);
                    }
                }
            }
            AgentEvent::InputResolved { request_id, .. } => {
                if let Some(h) = lock(&inner.runs).get(&chat_id) {
                    lock(&h.auto_answered).remove(request_id);
                }
                let question_open = inner.awaits_person(&chat_id, &run_id, Some(request_id));
                let status = if question_open {
                    SessionStatus::AwaitingInput
                } else {
                    SessionStatus::Working
                };
                inner.set_status(&chat_id, status, false);
            }
            _ => {}
        }

        let now = std::time::Instant::now();
        clock.observe(&event, now);
        inner.meter_tokens(&chat_id, now, |meter| {
            meter.observe(&event, clock.streaming(), now)
        });
        let event_exec_key = exec_correlator.key_for_event(&chat_id, &event);
        inner.publish_with_execution_key(&chat_id, &event, event_exec_key.as_deref());

        // Defensive rule from zeron: a mid-run SessionStarted re-emission (Claude SDK
        // background re-invocations) must not wipe the segment being written.
        let skip_fold = matches!(&event, AgentEvent::SessionStarted { .. }) && !folded.is_empty();
        if !skip_fold {
            fold_event_into_parts(&mut folded, &event);
            if let Some(ref key) = event_exec_key
                && let AgentEvent::ToolCall { id, .. } | AgentEvent::ToolResult { id, .. } = &event
            {
                stamp_execution_key(&mut folded, id, key);
            }
            let dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
            let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                .values_mut()
                .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                .chain(
                    pending_frozen_subagents
                        .iter_mut()
                        .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                )
                .collect();
            let obs = match &event {
                AgentEvent::ToolCall {
                    id,
                    call: zeron_proto::ToolCall::Exec { command },
                } if id != zeron_proto::LIVE_PLAN_TOOL_ID
                    && !exec_correlator.is_open_exec(&chat_id, id) =>
                {
                    if let Some(ref key) = event_exec_key {
                        exec_correlator.on_exec_open(
                            &chat_id,
                            id,
                            key,
                            command,
                            dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        )
                    } else {
                        exec_correlator.observe_dispatches(
                            dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        )
                    }
                }
                AgentEvent::ToolResult { id, .. } if exec_correlator.is_open_exec(&chat_id, id) => {
                    if let Some(key) = event_exec_key
                        .as_deref()
                        .map(str::to_owned)
                        .or_else(|| exec_correlator.key_for_exec(&chat_id, id))
                    {
                        exec_correlator.on_exec_close(
                            &chat_id,
                            id,
                            &key,
                            cli_grant_active,
                            dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        )
                    } else {
                        exec_correlator.observe_dispatches(
                            dispatches,
                            &mut folded,
                            &mut sub_folds,
                            &inner.journal,
                            &chat_id,
                        )
                    }
                }
                _ => exec_correlator.observe_dispatches(
                    dispatches,
                    &mut folded,
                    &mut sub_folds,
                    &inner.journal,
                    &chat_id,
                ),
            };
            redact_committed_docs(
                &inner,
                &chat_id,
                doc_ref,
                &frozen_subagent_docs,
                &obs.redact_committed,
            );
            flush_dirty_pending_subagents(
                &mut pending_frozen_subagents,
                &inner,
                &chat_id,
                &device_id,
                &frozen_subagent_docs,
            );
            if obs.mutated_current && !dirty {
                dirty = true;
                flush_at = next_commit(last_flush);
            }
            if matches!(
                event,
                AgentEvent::InputRequested { .. } | AgentEvent::InputResolved { .. }
            ) {
                zeron_doc::stamp_input_times(&mut folded, crate::now_ms());
            }
            if matches!(
                event,
                AgentEvent::ToolCall { .. } | AgentEvent::ToolResult { .. }
            ) {
                inner.bind_tool_parts(&chat_id, &run_id, &mut folded);
            }
            inner.note_activity(&chat_id, &event, &folded);
            // R2 sidecar PARKED (2026-08-10, product call): the fold's
            // summary/stats ARE the doc's whole record — no refs stamped, no
            // uploads. Full outputs survive only in the host's local run
            // journal. To reintroduce: `zeron_doc::sidecar_payload(&event)`
            // → `apply_sidecar_refs` → `doc_host.upload_tool_sidecar`, all
            // still in place and tested.
        }

        if let AgentEvent::UsageLimit { resets_at } = &event {
            turn_limit = Some(resets_at.or(turn_limit.flatten()));
            if resume_state.default_instance {
                inner.quota.note_limit(harness_id, *resets_at, now_ms());
            }
        }
        if let AgentEvent::Done {
            status,
            result,
            error,
            ..
        } = &event
        {
            let ends_compaction = queued_compaction(&inner, &chat_id, &run_id)
                .and_then(|queued| {
                    let mut queued = lock(&queued);
                    queued
                        .as_ref()
                        .is_some_and(|q| q.started || *status == DoneStatus::Interrupted)
                        .then(|| queued.take())
                        .flatten()
                })
                .map(|queued| {
                    let failure = error.clone().or_else(|| {
                        (*status == DoneStatus::Interrupted)
                            .then(|| COMPACTION_INTERRUPTED.to_string())
                    });
                    queued.finish(result.clone(), failure);
                })
                .is_some();
            if *status == DoneStatus::Completed && resume_state.default_instance {
                inner.quota.clear(harness_id);
            }
            if let Some(resets_at) = turn_limit.take()
                && !interrupted
                && let Some(schedule) = inner.resume_schedule.get()
            {
                schedule.note_limit(&chat_id, resets_at, last_user_entry(doc_ref), now_ms());
                if let Some(offer) = inner.limit_offer(&chat_id, harness_id) {
                    schedule.set_offer(&chat_id, offer);
                }
            }
            record_session_stats(
                doc_ref,
                &chat_id,
                pricing,
                resumed_from.as_deref(),
                clock.settle(std::time::Instant::now()),
            );
            inner.set_compacting(&chat_id, false);
            // A question still pending at turn end can never be legitimately
            // answered (its turn is over): drain the resolvers NOW, or a late
            // `respond_input` finds one, emits InputResolved, and un-parks
            // the session into Working with no turn behind it — stranded
            // Working, timer forever, reaper disarmed. Empty answers unblock
            // the harness-side bridge like an interrupt does.
            let pending = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| h.pending_inputs.clone());
            if let Some(pending) = pending {
                for (_, input) in lock(&pending).drain() {
                    let _ = input.tx.send(Vec::new());
                }
            }
            let message_status = match status {
                DoneStatus::Interrupted => MessageStatus::Aborted,
                DoneStatus::Completed | DoneStatus::Errored => MessageStatus::Complete,
            };
            // No dangling chips: a run that ends for ANY reason (completed,
            // errored, interrupted) terminally resolves its input parts — an
            // unresolved question must not outlive the run that asked it
            // (its resolver died with the run; an answer could never land).
            let lapsed = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| std::mem::take(&mut *lock(&h.lapsed_inputs)))
                .unwrap_or_default();
            for part in folded.iter_mut() {
                if let MessagePart::Input {
                    request_id,
                    resolved,
                    answers,
                    ..
                } = part
                {
                    if !*resolved && lapsed.contains_key(request_id.as_str()) {
                        continue;
                    }
                    if !*resolved {
                        // Never answered: it closed with the run.
                        *answers = Some(Vec::new());
                    }
                    *resolved = true;
                }
            }
            zeron_doc::stamp_input_times(&mut folded, crate::now_ms());
            // Drain any last-moment CLI dispatches BEFORE committing the final
            // segment so ambiguous/authenticated suppression lands in both the
            // transcript doc and journal output policy atomically.
            {
                let final_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
                let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                    .values_mut()
                    .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                    .chain(
                        pending_frozen_subagents
                            .iter_mut()
                            .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                    )
                    .collect();
                let obs = exec_correlator.observe_dispatches(
                    final_dispatches,
                    &mut folded,
                    &mut sub_folds,
                    &inner.journal,
                    &chat_id,
                );
                redact_committed_docs(
                    &inner,
                    &chat_id,
                    doc_ref,
                    &frozen_subagent_docs,
                    &obs.redact_committed,
                );
                flush_dirty_pending_subagents(
                    &mut pending_frozen_subagents,
                    &inner,
                    &chat_id,
                    &device_id,
                    &frozen_subagent_docs,
                );
            }
            // A Done landing on a PARKED session with nothing streamed (the
            // idle reaper's or an interrupt's own teardown) has no entry to
            // finalize — writing one would leave an empty aborted stub.
            let nothing_streamed = writer.is_none() && folded.is_empty();
            if !nothing_streamed {
                match finish_segment(
                    doc_ref,
                    writer.take(),
                    &entry_id,
                    &device_id,
                    segment_started,
                    &folded,
                    message_status,
                    cli_grant_active,
                ) {
                    Ok(Some(withheld)) => withheld_parent_segments.push(withheld),
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(chat = %chat_id, error = %err, "final segment finish failed");
                    }
                }
                inner.note_reply(&chat_id, &folded_text(&folded));
            }
            exec_correlator.finalize_turn(&inner.journal, &chat_id, cli_grant_active);
            // The turn's session has now seen the transcript through its reply.
            if let Some((session_id, cwd)) = &run_session {
                Inner::note_provider_session(&doc, harness_id, session_id, cwd, None);
            }
            if *status == DoneStatus::Completed {
                // A cleanly completed turn resets the auto-resume revival
                // budget: only consecutive crash-revive-crash cycles spend it.
                inner.journal.clear_resume_attempts(&chat_id);
            }
            // Exchange completed on an untitled chat → name it (fire-and-forget;
            // interrupted/errored turns never trigger naming).
            if *status == DoneStatus::Completed
                && let Ok(instance) = inner.instance_harness(&chat_id, harness_id)
            {
                if let Some(titles) = inner.titles.get() {
                    titles.maybe_generate(&chat_id, harness_id, instance, &user_prompt, &run_cwd);
                }
            }
            // A turn stopped in place: the runtime lives on, parked like a
            // completed turn. Steers it had accepted but not yet delivered
            // were cancelled with the turn (never delivered, never
            // confirmed) — drop them, or they would hold the parked session
            // Working forever.
            let stopped_in_place =
                *status == DoneStatus::Interrupted && stops_turn_in_place && !interrupted;
            // A steer that stopped the turn to be read at once
            // (`SessionsEngine::steer_now`) takes them to deliver again
            // ahead of itself: they were sent first, and still go.
            if stopped_in_place
                && let Some((ledger, redeliver_on_stop, redeliver)) = lock(&inner.runs)
                    .get(&chat_id)
                    .filter(|h| h.run_id == run_id)
                    .map(|h| {
                        (
                            h.routed_steers.clone(),
                            h.redeliver_on_stop.clone(),
                            h.redeliver.clone(),
                        )
                    })
            {
                let cancelled: Vec<RoutedSteer> = lock(&ledger).drain(..).collect();
                if redeliver_on_stop.swap(false, std::sync::atomic::Ordering::AcqRel) {
                    lock(&redeliver).extend(cancelled);
                }
            }
            // An accepted steer awaiting its boundary owns the continuation:
            // the previous Done is an internal handoff, not a completion ping.
            // So does a message the user already sent that is still on its
            // way (see `continues_with_sent_message`); rows the user queued
            // themselves still notify.
            let pending_steer = inner.has_pending_steers(&chat_id, &run_id);
            let completed_turn = (*status == DoneStatus::Completed
                && !interrupted
                && turn_was_active
                && !ends_compaction
                && !pending_steer
                && !inner.continues_with_sent_message(&chat_id))
            .then(|| entry_id.clone());
            // A continuation can settle before the turn it continued, so its suggestion may be that turn's.
            suggestion_for = completed_turn
                .clone()
                .filter(|_| !self_continued_turn)
                .map(|entry| {
                    let ticket = inner.predictions.ticket(&chat_id);
                    (entry, ticket)
                });
            // PERSISTENT SESSION: a cleanly completed turn on a steerable
            // harness PARKS instead of ending — child + mailbox stay warm for
            // the next routed dispatch; per-turn state resets for it.
            if (*status == DoneStatus::Completed || stopped_in_place)
                && steerable
                && !interrupted
                && !inner.registry.update_pending(harness_id)
            {
                folded.clear();
                dirty = false;
                entry_id = new_id();
                segment_started = now_ms();
                // Resume-retry is strictly a first-turn concern.
                saw_session_started = true;
                idle_since = Some(tokio::time::Instant::now());
                reap_deferred_until = None;
                self_continued_turn = false;
                let outcome = (!pending_steer && turn_was_active).then_some(*status);
                // A finished turn whose agent waits on background work that
                // will wake it parks into a wait: Waiting, its completion
                // held back (see [`ParkedWait`]).
                let on = waiting_on.borrow_and_update().clone();
                if completed_turn.is_some() && !on.is_empty() {
                    let since = Utc::now();
                    wait = Some(ParkedWait {
                        since,
                        completed_turn,
                        outcome,
                        grace: None,
                    });
                    inner.set_waiting(&chat_id, Some(zeron_proto::SessionWaiting { since, on }));
                    inner.set_status_with_completion(&chat_id, SessionStatus::Idle, false, None, false, None);
                    inner.computer_turn_ended(&chat_id, run_computer.end_turn());
                    continue;
                }
                wait = None;
                // Accepted steers still own this runtime. Publishing Idle
                // here lets the ordinary queue overtake that continuation.
                inner.set_status_with_completion(
                    &chat_id,
                    if pending_steer {
                        SessionStatus::Working
                    } else {
                        parked_status(&live_subagents)
                    },
                    false,
                    completed_turn,
                    !live_subagents.is_empty(),
                    outcome,
                );
                inner.computer_turn_ended(&chat_id, run_computer.end_turn());
                continue;
            }
            final_completed_turn = completed_turn;
            // Retiring an already parked process is not a new turn outcome.
            final_outcome = turn_was_active.then_some(*status);
            break match status {
                DoneStatus::Errored => SessionStatus::Errored,
                _ => SessionStatus::Idle,
            };
        }

        if !folded.is_empty() && !dirty {
            dirty = true;
            flush_at = next_commit(last_flush);
        }
    };

    // Revoke the run's CLI grant (and every derived child grant) BEFORE
    // draining final dispatches and revealing any withheld parent/subagent
    // Execs. Grant revocation synchronously closes the dispatch observer gate,
    // guaranteeing no post-drain CLI observation can ever arrive for this run.
    drop(_mcp_grant);
    drop(_extra_mcp_grants);

    // Drain any last-moment CLI dispatches BEFORE revealing withheld parent
    // segments, finalizing remaining subagents, and authorizing journal reads.
    {
        let final_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
        if !final_dispatches.is_empty() {
            let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = subagents
                .values_mut()
                .map(|s| (s.doc_id.as_str(), &mut s.folded, &mut s.dirty))
                .chain(
                    pending_frozen_subagents
                        .iter_mut()
                        .map(|p| (p.sink.doc_id.as_str(), &mut p.sink.folded, &mut p.sink.dirty)),
                )
                .collect();
            let obs = exec_correlator.observe_dispatches(
                final_dispatches,
                &mut folded,
                &mut sub_folds,
                &inner.journal,
                &chat_id,
            );
            redact_committed_docs(
                &inner,
                &chat_id,
                doc_ref,
                &frozen_subagent_docs,
                &obs.redact_committed,
            );
        }
    }
    // Reveal withheld parent segments in place once CLI provenance is closed
    // (ordinary commands show real command/output/resolved; suppressed commands
    // show `"zeron [redacted]"` or host-authenticated MCP identity).
    for mut seg in withheld_parent_segments.drain(..) {
        exec_correlator.redact_suppressed_parts(&chat_id, &mut seg.folded);
        let rendered = render_parts(&seg.folded);
        if let Err(err) =
            SegmentWriter::resume(doc_ref, seg.entry_index, seg.written).sync(&rendered)
        {
            tracing::warn!(chat = %chat_id, error = %err, "parent withheld segment reveal failed");
        }
    }
    for mut pending_sub in pending_frozen_subagents.drain(..) {
        let doc_id = pending_sub.sink.doc_id.clone();
        for seg in &mut pending_sub.sink.withheld_segments {
            exec_correlator.redact_suppressed_parts(&doc_id, &mut seg.folded);
        }
        exec_correlator.redact_suppressed_parts(&doc_id, &mut pending_sub.sink.folded);
        if let Some(json) = pending_sub.sink.finish(&device_id, pending_sub.status, false)
            && let Some(host) = inner.doc_host()
        {
            frozen_subagent_docs.insert(doc_id.clone());
            host.upload_tool_sidecar_durable(
                &chat_id,
                zeron_doc::SidecarPayload {
                    part_id: doc_id,
                    output: Some(json),
                    diff: None,
                },
            );
        }
    }
    // Any subagent still streaming when the run ends freezes as-is: the
    // parent process is gone, so nothing more can arrive on this stream.
    let ended = if interrupted { "stopped" } else { "failed" };
    let cut_off: std::collections::HashSet<String> = running_chips
        .drain()
        .chain(subagents.keys().cloned())
        .collect();
    for id in &cut_off {
        stamp_subagent_chip(
            doc_ref,
            &mut subagents,
            &mut chip_owners,
            inner.doc_host().as_ref(),
            id,
            None,
            ended,
        );
    }
    for (_, mut sink) in subagents.drain() {
        let doc_id = sink.doc_id.clone();
        for seg in &mut sink.withheld_segments {
            exec_correlator.redact_suppressed_parts(&doc_id, &mut seg.folded);
        }
        exec_correlator.redact_suppressed_parts(&doc_id, &mut sink.folded);
        zeron_doc::fold_event_into_parts(
            &mut sink.folded,
            &AgentEvent::Error {
                message: "Stopped: the chat's agent process ended before this subagent finished."
                    .into(),
            },
        );
        if let Some(json) = sink.finish(&device_id, MessageStatus::Aborted, false)
            && let Some(host) = inner.doc_host()
        {
            frozen_subagent_docs.insert(doc_id.clone());
            host.upload_tool_sidecar_durable(
                &chat_id,
                zeron_doc::SidecarPayload {
                    part_id: doc_id,
                    output: Some(json),
                    diff: None,
                },
            );
        }
    }
    // Only now — after the CLI grant is revoked, final observations are
    // drained, and parent/subagent docs are revealed/redacted — record final
    // `ToolOutputDecision::Allowed` entries for remaining ordinary Execs.
    exec_correlator.finalize_run(&inner.journal, &chat_id);
    inner.set_running_subagents(&chat_id, 0, Vec::new());
    // The runtime is gone, and its background processes with it.
    inner.set_background_tasks(&chat_id, Vec::new());
    // So is anything it waited on. A wait's held end stands, unless the
    // person stopped the run.
    if let Some(parked) = wait.take() {
        if !interrupted && final_completed_turn.is_none() {
            final_completed_turn = parked.completed_turn;
            final_outcome = final_outcome.or(parked.outcome);
        }
    }
    inner.set_waiting(&chat_id, None);
    lock(&inner.wait_state).remove(&chat_id);
    inner.set_blocked_on_wait(&chat_id, false);

    // Claim any accepted-but-unconfirmed steers BEFORE the handle goes away:
    // a routed send that raced this exit either finds its entry gone (we own
    // it — re-dispatched below) or reclaims it and starts a fresh run itself.
    let orphans: Vec<RoutedSteer> = lock(&inner.runs)
        .get(&chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| std::mem::take(&mut *lock(&h.routed_steers)).into())
        .unwrap_or_default();
    inner.remove_run(&chat_id, &run_id);
    inner.set_status_with_completion(
        &chat_id,
        final_status,
        false,
        final_completed_turn,
        false,
        final_outcome,
    );
    inner.computer_turn_ended(&chat_id, run_computer.end_turn());
    // A Stop cancels the messages it found waiting; one accepted after it
    // began is still the user's next message and must run.
    let orphans: Vec<RoutedSteer> = if inner
        .shutting_down
        .load(std::sync::atomic::Ordering::Acquire)
    {
        Vec::new()
    } else if interrupted {
        orphans.into_iter().filter(|s| s.after_stop).collect()
    } else {
        orphans
    };
    if !orphans.is_empty() {
        // The dying run accepted these into its mailbox but never confirmed a
        // Steered boundary (idle-reaper race, a mid-turn error discarding
        // queued boundary steers, a parked child death). Their user entries
        // are already in the transcript — a message that shows as sent must
        // never silently not run. Re-dispatch each as a fresh turn
        // (write_user_message dedupes by id; resume is engine-injected).
        let engine = SessionsEngine {
            inner: inner.clone(),
        };
        let chat = chat_id.clone();
        tokio::spawn(async move {
            for steer in orphans {
                let Some(mut request) = steer
                    .request
                    .map(|request| *request)
                    .or_else(|| engine.last_request(&chat))
                else {
                    tracing::warn!(chat = %chat, "orphaned steer lost: no run config to re-dispatch");
                    break;
                };
                request.prompt = steer.prompt.clone();
                request.resume = None;
                request.attachments = steer.attachments.clone();
                request.computer_control = steer.computer_control;
                tracing::info!(chat = %chat, "re-dispatching steer orphaned by a dying run");
                let Some(host) = engine.inner.doc_host() else {
                    tracing::warn!(chat = %chat, "orphaned steer lost: doc host unavailable");
                    break;
                };
                if let Err(err) = host
                    .dispatch_with_source_context(
                        &engine,
                        &chat,
                        harness_id,
                        request,
                        Some(steer.message_id.clone()),
                    )
                    .await
                {
                    tracing::warn!(chat = %chat, error = %err, "orphaned steer re-dispatch failed");
                    engine
                        .inner
                        .set_status(&chat, SessionStatus::Errored, false);
                    break;
                }
            }
        });
    }
}

fn dispatched_generation(doc: &SessionDoc, message_id: &str) -> Option<u64> {
    doc.read_commands()
        .ok()?
        .into_iter()
        .rev()
        .find(|command| match &command.payload {
            zeron_doc::SessionCommandPayload::Run { message_id: id, .. } => id == message_id,
            zeron_doc::SessionCommandPayload::Steer {
                message_id: Some(id),
                ..
            } => id == message_id,
            _ => false,
        })?
        .computer_generation
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(
        tokens: u64,
        baseline: u64,
        window: Option<u64>,
        stop: Option<u64>,
    ) -> ContextReading {
        ContextReading {
            tokens,
            baseline,
            window,
            stop,
        }
    }

    #[test]
    fn the_floor_counts_only_what_a_compaction_frees() {
        assert!(
            !reading(150_000, 0, None, None).past_floor(0),
            "0 turns it off"
        );
        assert!(reading(150_000, 0, None, None).past_floor(150_000));
        assert!(!reading(200_000, 60_000, None, None).past_floor(150_000));
        assert!(reading(210_000, 60_000, None, None).past_floor(150_000));
        assert!(!reading(150_000, 60_000, Some(200_000), None).past_floor(150_000));
        assert!(
            reading(158_000, 60_000, Some(200_000), None).past_floor(150_000),
            "70% of what the window leaves"
        );
        assert!(
            !reading(40_000, 90_000, None, None).past_floor(30_000),
            "a baseline above the reading frees nothing"
        );
    }

    fn session_at(status: SessionStatus, updated_at: chrono::DateTime<Utc>) -> Session {
        Session {
            held_by_subagents: false,
            compacting: false,
            compact_hold: None,
            running_subagent_models: Vec::new(),
            compact_plan: None,
            chat_id: "c".into(),
            device_id: "d".into(),
            status,
            started_at: None,
            updated_at,
            running_subagents: 0,
            background_tasks: Vec::new(),
            last_completed_turn: None,
            last_turn_outcome: None,
            terminal_activity: None,
            waiting: None,
            blocked_on_wait: false,
            goal: None,
        }
    }

    /// A live row is restamped often enough for shipped readers' 45 s gate,
    /// no oftener; a row parked idle with nothing running is never touched.
    #[test]
    fn liveness_touches_only_rows_that_expire_once_a_heartbeat_old() {
        let now = Utc::now();
        let ms = chrono::Duration::milliseconds;
        let beat = zeron_proto::view::SESSION_HEARTBEAT_MS;
        for status in [SessionStatus::Working, SessionStatus::AwaitingInput] {
            assert!(!touch_due(&session_at(status, now - ms(beat - 1)), now));
            assert!(touch_due(&session_at(status, now - ms(beat)), now));
        }
        // A due row is stored by the next check: at most 30 s apart, which
        // leaves shipped readers' 45 s gate 15 s for delivery and skew.
        let check = HEARTBEAT_CHECK.as_millis() as i64;
        assert!(beat + check <= 30_000);
        assert!(beat + check + 15_000 <= zeron_proto::view::SESSION_STALE_MS);

        let long_ago = now - chrono::Duration::minutes(20);
        assert!(!touch_due(&session_at(SessionStatus::Idle, long_ago), now));
        assert!(!touch_due(&session_at(SessionStatus::Errored, long_ago), now));
        let mut subagents = session_at(SessionStatus::Idle, long_ago);
        subagents.running_subagents = 1;
        assert!(touch_due(&subagents, now));
        let mut waiting = session_at(SessionStatus::Idle, long_ago);
        waiting.waiting = Some(zeron_proto::SessionWaiting {
            on: Vec::new(),
            since: long_ago,
        });
        assert!(touch_due(&waiting, now));
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_change_after_a_pause_commits_at_once_and_a_stream_stays_paced() {
        let window = std::time::Duration::from_millis(STREAM_COMMIT_MS);
        let start = tokio::time::Instant::now();
        assert_eq!(next_commit(None), start, "a turn's first token");
        assert_eq!(next_commit(Some(start)), start + window, "just committed: a window on");
        tokio::time::advance(window * 3).await;
        assert_eq!(next_commit(Some(start)), tokio::time::Instant::now(), "quiet since");
        tokio::time::advance(window / 2).await;
        let recent = tokio::time::Instant::now() - window / 4;
        assert_eq!(next_commit(Some(recent)), recent + window);
    }

    #[test]
    fn unreported_segments_are_priced_from_the_model_and_reported_totals_still_bank() {
        crate::model_prices::install_for_test(serde_json::json!({
            "openai": {"models": {"gpt-test": {"cost": {"input": 2, "output": 10, "cache_read": 0.2}}}}
        }));
        let doc = SessionDoc::init("priced").unwrap();
        let segment = |input, read, output| zeron_proto::SessionStats {
            turns: 1,
            input_tokens: input,
            cache_read_tokens: read,
            output_tokens: output,
            ..Default::default()
        };
        let codex = (HarnessId::Codex, Some("gpt-test"));
        record_session_stats(
            &doc,
            "priced",
            codex,
            None,
            Some(segment(1_000, 100_000, 500)),
        );
        let stats = doc.session_stats().unwrap();
        assert_eq!(stats.cost_micros, 2_000 + 20_000 + 5_000);
        assert!(stats.cost_estimated);
        let mut claude = segment(10, 0, 10);
        claude.note_cost("s", 0.5);
        record_session_stats(
            &doc,
            "priced",
            (HarnessId::ClaudeCode, Some("opus")),
            None,
            Some(claude),
        );
        let unknown = (HarnessId::Codex, Some("gpt-unknown"));
        record_session_stats(&doc, "priced", unknown, None, Some(segment(1, 0, 1)));
        let stats = doc.session_stats().unwrap();
        assert_eq!(stats.cost_usd(), Some(0.527));
        assert_eq!(stats.unpriced_turns, 1);
    }

    #[test]
    fn a_self_continued_turn_keeps_its_revoke_and_foreground_but_a_new_turn_resets_them() {
        let computer = super::RunComputer::new();
        computer.begin_turn("t1", true);
        assert!(computer.answer_foreground(Some("t1"), Some("bundle:a"), true));
        assert!(computer.answer_foreground(Some("t1"), Some("bundle:b"), false));
        assert_eq!(computer.revoke_turn().as_deref(), Some("t1"));
        assert_eq!(computer.end_turn().as_deref(), Some("t1"));
        computer.begin_turn("t1", true);
        let resumed = computer.turn().unwrap();
        assert!(resumed.desktop_revoked, "a parked resume stays revoked");
        assert_eq!(
            resumed.foreground,
            super::ComputerTurnForeground {
                declined: true,
                apps: vec!["bundle:a".into()],
            }
        );
        computer.begin_turn("t1", true);
        assert!(computer.turn().unwrap().desktop_revoked);
        computer.begin_turn("t2", true);
        let next = computer.turn().unwrap();
        assert!(!next.desktop_revoked);
        assert_eq!(next.foreground, super::ComputerTurnForeground::default());
        computer.end_turn();
        computer.begin_turn("t1", true);
        assert!(!computer.turn().unwrap().desktop_revoked);
    }

    #[test]
    fn cursor_recovery_converts_rich_messages_before_json_encoding() {
        let doc = zeron_doc::SessionDoc::init("cursor-rich-recovery").unwrap();
        let skill = zeron_proto::invocation::Invocation::Skill {
            name: "review \"quoted\"".into(),
            path: "/repo/quoted \"path\"/SKILL.md".into(),
            command: None,
        }
        .link();
        let previous = format!("Previous {skill}\nSecond line with \\ and \"quotes\"");
        doc.push_message(&zeron_doc::SessionMessageEntry {
            id: "u1".into(),
            role: zeron_doc::MessageRole::User,
            parts: vec![zeron_doc::MessagePart::Text {
                id: "u1-text".into(),
                text: previous.clone(),
            }],
            created_at: 0,
            device_id: "test".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        })
        .unwrap();
        let current = format!("Current {skill}\nKeep **Markdown**");
        let delivered = super::cursor_unstarted_history(&doc, "u2", &current, false).unwrap();
        let (_, json) = delivered.split_once('\n').unwrap();
        let parsed: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(
            parsed["currentUserMessage"],
            zeron_proto::invocation::harness_prompt(&current, zeron_proto::HarnessId::Cursor)
        );
        assert_eq!(
            parsed["previousUserMessages"][0],
            zeron_proto::invocation::harness_prompt(&previous, zeron_proto::HarnessId::Cursor)
        );
    }

    #[test]
    fn cursor_without_a_session_id_retains_only_preceding_user_messages() {
        let doc = zeron_doc::SessionDoc::init("cursor-unstarted").unwrap();
        for (id, role, text) in [
            (
                "u1",
                zeron_doc::MessageRole::User,
                "first interrupted request",
            ),
            ("a1", zeron_doc::MessageRole::Assistant, "partial output"),
            ("u2", zeron_doc::MessageRole::User, "current request"),
            ("u3", zeron_doc::MessageRole::User, "future pending request"),
        ] {
            doc.push_message(&zeron_doc::SessionMessageEntry {
                id: id.into(),
                role,
                parts: vec![zeron_doc::MessagePart::Text {
                    id: format!("{id}-text"),
                    text: text.into(),
                }],
                created_at: 0,
                device_id: "test".into(),
                status: None,
                continuation_of: None,
                from_chat_id: None,
                fork_import: false,
                answers_request_id: None,
                duration_ms: None,
            })
            .unwrap();
        }
        assert_eq!(
            super::cursor_unstarted_history(&doc, "u1", "first interrupted request", false)
                .unwrap(),
            "first interrupted request"
        );
        let prompt = super::cursor_unstarted_history(&doc, "u2", "current request", false).unwrap();
        assert!(prompt.contains("first interrupted request"));
        assert!(prompt.contains("current request"));
        assert!(!prompt.contains("partial output"));
        assert!(!prompt.contains("future pending request"));
        assert!(prompt.contains("do not rerun prior tools or side effects"));
        assert_eq!(
            super::cursor_unstarted_history(&doc, "u2", "current request", true).unwrap(),
            "current request",
            "content from the preceding turn is already in the native session"
        );
        assert!(
            super::cursor_unstarted_history(&doc, "u3", "future pending request", true)
                .unwrap()
                .contains("current request"),
            "an unacknowledged prompt after an older checkpoint must survive"
        );
        assert_eq!(doc.read_entries().unwrap().len(), 4);
    }

    use zeron_proto::{HarnessId, RunRequest, SandboxLevel};

    #[test]
    fn an_agent_compaction_request_survives_a_restart() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let engine = || {
            SessionsEngine::new(
                "host".into(),
                Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
                Arc::new(HarnessRegistry::new()),
            )
        };
        let request = AgentCompact {
            focus: Some("keep the plan".into()),
            continue_with: Some("go on".into()),
            after_user: Some("msg-1".into()),
        };
        engine()
            .inner
            .edit_agent_compacts(|compacts| compacts.insert("chat".into(), request.clone()));

        let restarted = engine();
        assert_eq!(
            lock(&restarted.inner.agent_compacts).get("chat"),
            Some(&request)
        );
        restarted.surface_waiting_agent_compacts();
        let row = restarted
            .session_status("chat")
            .expect("a settled row to schedule from");
        assert_eq!(row.status, SessionStatus::Idle);
        assert_eq!(row.compact_plan, Some(zeron_proto::CompactPlan::Agent));

        restarted
            .inner
            .edit_agent_compacts(|compacts| compacts.remove("chat"));
        assert!(!engine().agent_compact_waiting("chat"));
    }

    #[test]
    fn pending_branch_caches_misses_and_tracks_lifecycle_updates() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        assert!(sessions.inner.pending_branch("chat").is_none());
        assert!(matches!(
            lock(&sessions.inner.pending_branches).get("chat"),
            Some(None)
        ));
        let branch = SessionBranch {
            keep: Some("reply-1".into()),
            drop: None,
        };
        sessions
            .inner
            .set_pending_branch("chat", branch.clone(), None);
        assert_eq!(sessions.inner.pending_branch("chat"), Some(branch));
        sessions
            .inner
            .remember_harness_session("chat", "session", "/tmp", HarnessId::Mock);
        assert!(sessions.inner.pending_branch("chat").is_none());
        assert!(matches!(
            lock(&sessions.inner.pending_branches).get("chat"),
            Some(None)
        ));
    }

    #[test]
    fn a_fork_instant_outlives_its_branch_and_later_rewinds() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        let at = "2026-09-22T17:30:00.000Z".to_string();
        let branch = SessionBranch {
            keep: Some("reply-1".into()),
            drop: None,
        };
        sessions
            .inner
            .set_pending_branch("fork", branch.clone(), Some(at.clone()));
        let mut request = request();
        request.resume = Some("source".into());
        sessions.inner.inject_branch("fork", &mut request);
        assert_eq!(request.branch, Some(branch.clone()));
        assert_eq!(request.forked_at.as_deref(), Some(at.as_str()));

        journal
            .append(
                "fork",
                &AgentEvent::SessionStarted {
                    harness: HarnessId::ClaudeCode,
                    model: "m".into(),
                    tools: Vec::new(),
                    cwd: "/tmp".into(),
                    session_id: "forked".into(),
                    assistant_message_id: "a".into(),
                },
            )
            .unwrap();
        sessions
            .inner
            .remember_harness_session("fork", "forked", "/tmp", HarnessId::Mock);
        sessions.inner.set_pending_branch("fork", branch, None);

        let restarted =
            SessionsEngine::new("host".into(), journal, Arc::new(HarnessRegistry::new()));
        let mut request = request_with_resume("forked");
        restarted.inner.inject_branch("fork", &mut request);
        assert_eq!(request.forked_at.as_deref(), Some(at.as_str()));

        let mut fresh = request_with_resume("forked");
        fresh.resume = None;
        restarted.inner.inject_branch("fork", &mut fresh);
        assert_eq!(fresh.forked_at, None);

        let mut plain = request_with_resume("other");
        restarted.inner.inject_branch("plain", &mut plain);
        assert_eq!(plain.forked_at, None);
        assert_eq!(plain.branch, None);
    }

    #[test]
    fn the_device_prompt_block_rides_the_tool_server_only_while_agents_may_use_devices() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let guidance = |data: &str, settings: Option<&str>| {
            let data = dir.path().join(data);
            std::fs::create_dir_all(&data).unwrap();
            if let Some(settings) = settings {
                std::fs::write(data.join("device-hub-settings.json"), settings).unwrap();
            }
            let sessions = SessionsEngine::new(
                "host".into(),
                journal.clone(),
                Arc::new(HarnessRegistry::new()),
            );
            sessions.set_ipc_port(4242);
            sessions.set_device_hub(crate::device_hub::DeviceHub::start(&data));
            [false, true].map(|computer| {
                sessions
                    .inner
                    .run_guidance("chat", computer, "")
                    .unwrap()
            })
        };
        for text in guidance("off", None) {
            assert!(!text.contains("## Zeron devices"));
        }
        let on = r#"{"enabled": true, "agentAccessEnabled": true}"#;
        for text in guidance("on", Some(on)) {
            assert!(
                text.ends_with(crate::device_hub::DEVICE_TOOL_INSTRUCTIONS),
                "{text}"
            );
            assert!(text.contains(crate::routing::guidance::BASE));
            assert!(text.contains(zeron_proto::html_render::GUIDANCE));
        }
    }

    #[test]
    fn native_policy_off_drops_claudes_sub_agent_tool_only() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let registry = Arc::new(HarnessRegistry::new());
        let sessions = SessionsEngine::new("host".into(), journal, registry.clone());
        let tools = |harness| {
            let mut disabled = vec!["WebFetch".to_string()];
            sessions
                .inner
                .apply_native_policy("chat", harness, &mut disabled);
            sessions
                .inner
                .apply_native_policy("chat", harness, &mut disabled);
            disabled
        };
        assert_eq!(tools(HarnessId::ClaudeCode), ["WebFetch"]);
        registry
            .set_routing_settings(crate::routing::RoutingSettings {
                native: crate::routing::NativePolicy::Off,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            tools(HarnessId::ClaudeCode),
            ["WebFetch", "Agent", "Task", "Workflow"]
        );
        assert_eq!(tools(HarnessId::Codex), ["WebFetch"]);
        let mut settings = zeron_proto::tools::ToolSettings::default();
        settings.set_group(ToolGroup::Delegation, false);
        registry.set_tool_settings(settings);
        assert_eq!(tools(HarnessId::ClaudeCode), ["WebFetch"]);
    }

    #[test]
    fn a_tool_group_turned_off_drops_its_prompt_block() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let registry = Arc::new(HarnessRegistry::new());
        let sessions = SessionsEngine::new("host".into(), journal, registry.clone());
        sessions.set_ipc_port(4242);
        let guidance = |computer| {
            sessions
                .inner
                .run_guidance("chat", computer, "")
        };
        let mut settings = zeron_proto::tools::ToolSettings::default();
        settings.set_tool("create_chat", false);
        registry.set_tool_settings(settings.clone());
        assert_eq!(
            guidance(false),
            Some(format!(
                "{}\n\n{}",
                crate::routing::guidance::BASE,
                zeron_proto::html_render::GUIDANCE
            ))
        );
        settings.set_tool("html_render", false);
        settings.set_tool("show_visual", false);
        settings.set_tool("show_image", false);
        registry.set_tool_settings(settings.clone());
        assert_eq!(
            guidance(false).as_deref(),
            Some(crate::routing::guidance::BASE)
        );
        settings.set_group(ToolGroup::Delegation, false);
        registry.set_tool_settings(settings.clone());
        assert_eq!(guidance(false), None);
        let computer = guidance(true).unwrap();
        assert!(computer.starts_with("## Zeron computer use\n"));
        assert!(!computer.contains(crate::routing::guidance::BASE));
        for name in zeron_proto::computer::ZERON_COMPUTER_TOOL_NAMES {
            settings.set_tool(name, false);
        }
        registry.set_tool_settings(settings);
        assert_eq!(guidance(true), None);
    }

    #[test]
    fn the_host_system_prompt_leads_the_run_guidance() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let registry = Arc::new(HarnessRegistry::new());
        let sessions = SessionsEngine::new("host".into(), journal, registry.clone());
        sessions.set_ipc_port(4242);
        let mut settings = zeron_proto::tools::ToolSettings::default();
        settings.set_group(ToolGroup::Delegation, false);
        settings.set_group(ToolGroup::Pages, false);
        registry.set_tool_settings(settings);
        let guidance = || {
            sessions
                .inner
                .run_guidance("chat", false, &sessions.inner.instructions_for("chat"))
        };
        assert_eq!(guidance(), None);
        registry
            .set_system_prompt("  Always reply in Vietnamese.  ")
            .unwrap();
        assert_eq!(guidance().as_deref(), Some("Always reply in Vietnamese."));
        assert!(registry.set_system_prompt(&"x".repeat(16_001)).is_err());
    }

    fn request_with_resume(session: &str) -> RunRequest {
        RunRequest {
            resume: Some(session.into()),
            ..request()
        }
    }

    #[test]
    fn a_goal_is_held_on_the_session_row_from_the_recorded_frames() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let sessions = SessionsEngine::new("host".into(), journal, Arc::new(HarnessRegistry::new()));
        let feedback = |recording: &str| -> Vec<GoalReading> {
            recording
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|frame| frame["isSynthetic"] == true)
                .filter_map(|frame| {
                    let text = frame["message"]["content"][0]["text"].as_str()?;
                    Some(GoalReading::Check {
                        feedback: text.strip_prefix("Stop hook feedback:\n")?.to_owned(),
                    })
                })
                .collect()
        };
        let standing = |condition: Option<&str>, turns: Option<u32>, reason: Option<&str>| GoalReading::Status {
            active: true,
            condition: condition.map(str::to_owned),
            turns,
            last_reason: reason.map(str::to_owned),
        };
        let gone = || GoalReading::Status { active: false, condition: None, turns: None, last_reason: None };
        let imp = include_str!("../../harness/tests/fixtures/claude/live-2.1.337-goal-imp.jsonl");
        let never = "the file never.txt exists in this folder. You must not create, write or edit any file and must not run any command.";
        let checks = feedback(imp);
        assert_eq!(checks.len(), 9);
        let GoalReading::Check { feedback: last } = checks.last().unwrap().clone() else {
            unreachable!()
        };

        sessions.inner.set_status("imp", SessionStatus::Working, true);
        let mut notes = Vec::new();
        let mut read = |chat: &str, reading: GoalReading| {
            notes.extend(sessions.read_goal(chat, &reading));
        };
        read("imp", GoalReading::Set { condition: never.into() });
        assert_eq!(sessions.goal("imp").map(|g| (g.turns, g.paused)), Some((0, None)));
        for check in checks {
            read("imp", check);
        }
        read("imp", GoalReading::Check { feedback: "[my-own-stop-hook.sh]: not yet".into() });
        read("imp", GoalReading::Cap);
        read("imp", standing(None, None, None));
        sessions.inner.goal_turn_ended("imp", DoneStatus::Completed);
        sessions.inner.set_status("imp", SessionStatus::Idle, false);
        sessions.inner.set_working_compacting("imp");
        assert_eq!(sessions.goal("imp").unwrap().paused, Some(GoalPause::Cap), "a compaction is no message");
        sessions.inner.set_status("imp", SessionStatus::Idle, false);
        let goal = sessions.goal("imp").unwrap();
        assert_eq!(goal.turns, 9);
        assert_eq!(goal.paused, Some(GoalPause::Cap));
        assert_eq!(
            goal.last_reason.as_deref(),
            last.strip_prefix(&format!("[{never}]: ")).map(str::trim)
        );
        assert_eq!(
            lock(&sessions.inner.statuses)["imp"].goal.as_ref(),
            Some(&goal),
            "the row every client reads"
        );

        sessions.inner.set_status("imp", SessionStatus::Working, true);
        assert_eq!(sessions.goal("imp").unwrap().paused, None, "any message starts it again");
        read("imp", gone());
        assert_eq!(sessions.goal("imp"), None);

        sessions.inner.set_status("int", SessionStatus::Working, true);
        read("int", GoalReading::Set { condition: "six lines".into() });
        read("int", GoalReading::Check { feedback: "[six lines]: Only one.".into() });
        read("int", standing(Some("six lines"), Some(3), Some("Only two.")));
        read("int", standing(Some("six lines"), Some(0), None));
        sessions.inner.goal_turn_ended("int", DoneStatus::Interrupted);
        assert_eq!(
            sessions.goal("int").map(|g| (g.turns, g.last_reason, g.paused)),
            Some((3, Some("Only two.".to_owned()), Some(GoalPause::Stopped)))
        );
        read("int", GoalReading::Cleared);
        assert_eq!(sessions.goal("int"), None);

        sessions.inner.set_status("lost", SessionStatus::Working, true);
        read("lost", GoalReading::Check { feedback: "[four lines]: Three.".into() });
        read("lost", GoalReading::Cap);
        assert_eq!(sessions.goal("lost"), None);
        read("lost", standing(Some("four lines"), Some(9), Some("Three.")));
        assert_eq!(
            sessions.goal("lost").map(|g| (g.condition, g.turns, g.last_reason, g.paused)),
            Some(("four lines".to_owned(), 9, Some("Three.".to_owned()), Some(GoalPause::Cap))),
            "a goal Claude Code holds and Zeron lost is taken from its status"
        );
        read("untracked", gone());
        assert_eq!(sessions.goal("untracked"), None);

        sessions.inner.set_status("swap", SessionStatus::Working, true);
        read("swap", GoalReading::Set { condition: "two lines".into() });
        read("swap", GoalReading::Check { feedback: "[two lines]: One.".into() });
        read("swap", standing(Some("three lines"), Some(1), None));
        assert_eq!(
            sessions.goal("swap").map(|g| (g.condition, g.turns, g.last_reason)),
            Some(("three lines".to_owned(), 1, None)),
            "a status naming another condition replaces the held goal"
        );

        sessions.inner.set_status("stale", SessionStatus::Working, true);
        read("stale", GoalReading::Cap);
        sessions.inner.goal_turn_ended("stale", DoneStatus::Completed);
        read("stale", standing(Some("four lines"), Some(2), None));
        assert_eq!(
            sessions.goal("stale").map(|g| g.paused),
            Some(None),
            "a cap seen in an earlier turn with no goal held is gone"
        );

        sessions.inner.set_status("owed", SessionStatus::Idle, false);
        read("owed", GoalReading::Set { condition: "one line".into() });
        assert!(sessions.finish_goal_clear("owed", false));
        assert!(sessions.inner.goal_clear_owed("owed"));
        let reopened = || {
            let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
            SessionsEngine::new("host".into(), journal, Arc::new(HarnessRegistry::new()))
        };
        assert!(reopened().inner.goal_clear_owed("owed"), "an owed clear outlives a restart");
        read("owed", standing(Some("one line"), Some(0), None));
        assert_eq!(sessions.goal("owed"), None, "a clear still owed keeps the goal gone");
        assert!(sessions.inner.goal_clear_owed("owed"));
        read("owed", GoalReading::Cleared);
        assert!(!sessions.inner.goal_clear_owed("owed"));
        assert!(!reopened().inner.goal_clear_owed("owed"));

        let claude_session = |id: &str| {
            lock(&sessions.inner.harness_sessions).insert(
                "fresh".into(),
                HarnessSessionRef { session_id: id.into(), cwd: "/w".into(), harness: Some(HarnessId::ClaudeCode) },
            );
        };
        sessions.inner.set_status("fresh", SessionStatus::Working, true);
        claude_session("cc-1");
        read("fresh", GoalReading::Set { condition: "two lines".into() });
        claude_session("cc-2");
        read("fresh", gone());
        assert_eq!(sessions.goal("fresh"), None, "another Claude Code session never met it");
        read("fresh", GoalReading::Set { condition: "two lines".into() });
        sessions.drop_goal("fresh");
        assert_eq!(sessions.goal("fresh"), None);

        sessions.inner.set_status("failed", SessionStatus::Working, true);
        read("failed", GoalReading::Set { condition: "two lines".into() });
        read("failed", GoalReading::Dropped);
        assert_eq!(sessions.goal("failed"), None, "a goal Claude Code dropped with a failed turn was not met");

        sessions.inner.set_status("odd", SessionStatus::Working, true);
        read("odd", GoalReading::Set { condition: "two lines".into() });
        read("odd", GoalReading::Check { feedback: "[two lines]: One.".into() });
        read("odd", standing(Some("two lines (2 rounds)"), None, None));
        assert_eq!(
            sessions.goal("odd").map(|g| (g.condition, g.turns)),
            Some(("two lines".to_owned(), 1)),
            "a count that cannot be read leaves the held goal as it is"
        );

        assert_eq!(
            notes,
            [
                "Claude Code stopped after 9 goal checks without progress.".to_owned(),
                format!("Goal met after 10 turns: {never}"),
                "Goal cleared: six lines".to_owned(),
                "Claude Code stopped after 9 goal checks without progress.".to_owned(),
            ]
        );

        let chip = zeron_proto::invocation::Invocation::Command { name: "goal".into() }.link();
        for typed in ["/goal clear", "/goal  STOP ", "/goal cancel", &format!("{chip} reset")] {
            assert!(is_goal_clear(typed), "{typed}");
        }
        for typed in ["/goalclear", "/goal clear the cache", "/goal", "clear", &format!("{chip} the tests pass")] {
            assert!(!is_goal_clear(typed), "{typed}");
        }
    }

    #[tokio::test]
    async fn a_goal_clear_queued_from_another_device_is_taken_at_the_host_s_drain() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble(
            dir.path(),
            Arc::new(crate::HarnessRegistry::new()),
            HarnessId::Mock,
            None,
        )
        .unwrap();
        core.workspace
            .create_chat("g", None, Some(&core.device_id), None, Some(dir.path().display().to_string()))
            .unwrap();
        core.sessions.inner.set_status("g", SessionStatus::Working, true);
        core.sessions.read_goal("g", &GoalReading::Set { condition: "six lines".into() });
        let handle = core.doc_host.open("g").unwrap();
        handle
            .doc()
            .push_queued(&zeron_doc::QueuedMessage {
                config: None,
                id: "from-phone".into(),
                text: "/goal clear".into(),
                attachments: Vec::new(),
                hold_for_turn_end: false,
                issued_by: "phone".into(),
                issued_at: now_ms(),
                edited_at: None,
                delivery_gate: None,
                from_chat_id: None,
                computer_generation: None,
                delegated_tasks: Vec::new(),
                task_steps: Vec::new(),
                input_request: None,
                engine_sent: false,
            })
            .unwrap();
        core.doc_host.drain_queue(&handle).await;
        assert!(handle.doc().read_queue().unwrap().is_empty(), "the row never waits for the loop to end");
        let mine: Vec<_> = handle
            .doc()
            .read_entries()
            .unwrap()
            .into_iter()
            .filter(|entry| entry.id == "from-phone")
            .collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].role, MessageRole::User);
    }

    #[test]
    fn a_claude_run_s_memory_folder_is_read_back_from_the_journal() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let started = |harness: HarnessId| AgentEvent::SessionStarted {
            harness,
            model: "m".into(),
            tools: Vec::new(),
            cwd: "/w".into(),
            session_id: "s".into(),
            assistant_message_id: "a".into(),
        };
        let folder = |path: Option<&str>| AgentEvent::MemoryFolder {
            path: path.map(str::to_owned),
            config: Some("/home/u/.claude".into()),
        };
        let memory = "/home/u/.claude/projects/-w/memory/";
        let cases: [(&str, Vec<AgentEvent>); 4] = [
            (
                "claude",
                vec![
                    started(HarnessId::ClaudeCode),
                    folder(Some("/old/memory/")),
                    started(HarnessId::ClaudeCode),
                    folder(Some(memory)),
                    AgentEvent::TextDelta { text: "hi".into() },
                ],
            ),
            (
                "switched",
                vec![
                    started(HarnessId::ClaudeCode),
                    folder(Some(memory)),
                    started(HarnessId::Codex),
                ],
            ),
            (
                "turned-off",
                vec![
                    started(HarnessId::ClaudeCode),
                    folder(Some(memory)),
                    started(HarnessId::ClaudeCode),
                    folder(None),
                ],
            ),
            (
                "older-cli",
                vec![
                    started(HarnessId::ClaudeCode),
                    folder(Some(memory)),
                    started(HarnessId::ClaudeCode),
                ],
            ),
        ];
        for (chat, events) in &cases {
            for event in events {
                journal.append(chat, event).unwrap();
            }
        }
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        assert_eq!(
            sessions.claude_memory_folder("claude"),
            Some((memory.to_string(), Some("/home/u/.claude".to_string())))
        );
        for chat in ["switched", "turned-off", "older-cli", "never-ran"] {
            assert_eq!(sessions.claude_memory_folder(chat), None, "{chat}");
        }
        assert_eq!(lock(&sessions.inner.memory_folders).len(), 1);
    }

    #[test]
    fn a_tool_diff_is_read_back_from_the_journal_through_the_subagent_tag() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        let diff = |new_text: &str| ToolDiff {
            path: "/w/a.rs".into(),
            old_text: None,
            new_text: new_text.into(),
            line_offset: None,
        };
        let result = |id: &str, diff: Option<ToolDiff>| AgentEvent::ToolResult {
            id: id.into(),
            is_error: false,
            output: None,
            diff,
            exit_code: None,
            image_payloads: Vec::new(),
            preview_paths: Vec::new(),
        };
        journal
            .append("chat", &result("t1", Some(diff("one"))))
            .unwrap();
        journal.append("chat", &result("t2", None)).unwrap();
        journal
            .append(
                "chat",
                &AgentEvent::Subagent {
                    parent_tool_use_id: "spawn".into(),
                    event: Box::new(result("t3", Some(diff("child")))),
                },
            )
            .unwrap();
        assert_eq!(
            sessions.journaled_tool_diff("chat", "t1"),
            Some(diff("one"))
        );
        assert_eq!(
            sessions.journaled_tool_diff("chat", "t3"),
            Some(diff("child"))
        );
        // The subagent tab asks by its own doc id.
        assert_eq!(
            sessions.journaled_tool_diff(&subagent_doc_id("chat", "spawn"), "t3"),
            Some(diff("child"))
        );
        assert_eq!(sessions.journaled_tool_diff("chat", "t2"), None);
        assert_eq!(sessions.journaled_tool_diff("other", "t1"), None);
    }

    #[tokio::test]
    async fn generated_image_failure_is_sanitized_even_inside_subagents() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let source = "/outside/private/source.png";
        let event = AgentEvent::Subagent {
            parent_tool_use_id: "child".into(),
            event: Box::new(AgentEvent::GeneratedImage {
                id: "i:image".into(),
                path: source.into(),
                name: "secret".into(),
                mime_type: "bad".into(),
            }),
        };
        let events = sessions
            .inner
            .prepare_generated_image("chat", event, &mut std::collections::HashSet::new())
            .await;
        assert_eq!(events.len(), 2);
        let mut parts = vec![];
        fold_event_into_parts(
            &mut parts,
            &AgentEvent::ToolCall {
                id: "i".into(),
                call: zeron_proto::ToolCall::Unknown {
                    name: "Generate image".into(),
                    input: None,
                },
            },
        );
        for event in &events {
            sessions.inner.publish("chat", event);
            let AgentEvent::Subagent {
                parent_tool_use_id,
                event,
            } = event
            else {
                panic!("lost owner")
            };
            assert_eq!(parent_tool_use_id, "child");
            fold_event_into_parts(&mut parts, event);
        }
        assert!(matches!(
            parts[0],
            MessagePart::Tool {
                is_error: true,
                resolved: true,
                ..
            }
        ));
        assert!(matches!(parts[1], MessagePart::Error { .. }));
        let journal =
            serde_json::to_string(&sessions.inner.journal.replay("chat", 0).unwrap()).unwrap();
        assert!(!journal.contains(source));
        assert!(!journal.contains("secret"));
    }

    /// A picture read again in a chat (another call, another subagent) is
    /// the same file, not a copy per read; another chat's is its own; and a
    /// chat's files share its prefix, for whatever clears a chat's away.
    #[test]
    fn a_chats_tool_pictures_are_one_file_each_under_its_prefix() {
        let png = b"\x89PNG one";
        let id = super::tool_image_id("chat-a", png);
        assert_eq!(id, super::tool_image_id("chat-a", png));
        assert_ne!(id, super::tool_image_id("chat-a", b"\x89PNG two"));
        assert_ne!(id, super::tool_image_id("chat-b", png));
        let prefix = &id[..id.rfind('-').unwrap() + 1];
        assert!(super::tool_image_id("chat-a", b"\x89PNG two").starts_with(prefix));
        assert!(!super::tool_image_id("chat-b", png).starts_with(prefix));
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-' || b.is_ascii_lowercase()),
            "{id}"
        );
    }

    #[tokio::test]
    async fn tool_result_images_are_stored_inside_uploads() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let uploads_dir = dir.path().join("uploads");
        std::fs::create_dir_all(&uploads_dir).unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let uploads = crate::uploads::Uploads::from_root(&uploads_dir);
        sessions.set_generated_images(uploads.clone(), dir.path().join("generated"));
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let payload = || AgentEvent::Subagent {
            parent_tool_use_id: "child".into(),
            event: Box::new(AgentEvent::ToolResult {
                exit_code: None,
                id: "tool-1".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: vec![zeron_proto::ToolResultImage {
                    name: "1.png".into(),
                    data_base64: png_b64.into(),
                }],
            }),
        };
        let events = sessions
            .inner
            .prepare_generated_image("chat", payload(), &mut std::collections::HashSet::new())
            .await;
        assert_eq!(events.len(), 1);
        let AgentEvent::Subagent {
            parent_tool_use_id,
            event,
        } = &events[0]
        else {
            panic!("lost owner");
        };
        assert_eq!(parent_tool_use_id, "child");
        let AgentEvent::ToolResult {
            preview_paths,
            image_payloads,
            is_error,
            ..
        } = event.as_ref()
        else {
            panic!("expected a tool result");
        };
        assert!(!*is_error);
        assert!(image_payloads.is_empty());
        assert_eq!(preview_paths.len(), 1);
        assert!(
            std::path::Path::new(&preview_paths[0]).starts_with(&uploads_dir),
            "{}",
            preview_paths[0]
        );
        let chunk = uploads.read_chunk(&preview_paths[0], 0, &[]).unwrap();
        assert!(chunk.done);
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(chunk.data)
                .unwrap(),
            base64::engine::general_purpose::STANDARD
                .decode(png_b64)
                .unwrap()
        );
        let again = sessions
            .inner
            .prepare_generated_image("chat", payload(), &mut std::collections::HashSet::new())
            .await;
        let AgentEvent::Subagent {
            event: again_event, ..
        } = &again[0]
        else {
            panic!("lost owner");
        };
        let AgentEvent::ToolResult {
            preview_paths: again_paths,
            ..
        } = again_event.as_ref()
        else {
            panic!("expected a tool result");
        };
        assert_eq!(again_paths, preview_paths);
        sessions.inner.publish("chat", &events[0]);
        let journal =
            serde_json::to_string(&sessions.inner.journal.replay("chat", 0).unwrap()).unwrap();
        assert!(!journal.contains(png_b64));
        // (As the journal's JSON writes it: a Windows path's `\` escaped.)
        let stored = serde_json::to_string(&preview_paths[0]).unwrap();
        assert!(journal.contains(stored.trim_matches('"')), "{journal}");

        let bad = AgentEvent::ToolResult {
            exit_code: None,
            id: "tool-2".into(),
            is_error: false,
            output: None,
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: vec![zeron_proto::ToolResultImage {
                name: "note.txt".into(),
                data_base64: base64::engine::general_purpose::STANDARD
                    .encode(b"not an image")
                    .into(),
            }],
        };
        let rejected = sessions
            .inner
            .prepare_generated_image("chat", bad, &mut std::collections::HashSet::new())
            .await;
        assert!(matches!(
            &rejected[..],
            [AgentEvent::ToolResult {
                preview_paths,
                image_payloads,
                is_error: false,
                ..
            }] if preview_paths.is_empty() && image_payloads.is_empty()
        ));

        // Paths an adapter put on a result are not the engine's copies: they
        // never reach the doc, with stored pictures or without.
        for payloads in [
            Vec::new(),
            vec![zeron_proto::ToolResultImage {
                name: "1.png".into(),
                data_base64: png_b64.into(),
            }],
        ] {
            let stored_any = !payloads.is_empty();
            let named = AgentEvent::ToolResult {
                exit_code: None,
                id: "tool-3".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: vec!["/dev/zero".into(), "/etc/hosts".into()],
                image_payloads: payloads,
            };
            let out = sessions
                .inner
                .prepare_generated_image("chat", named, &mut std::collections::HashSet::new())
                .await;
            let [AgentEvent::ToolResult { preview_paths, .. }] = &out[..] else {
                panic!("expected one tool result, got {out:?}");
            };
            assert!(
                preview_paths
                    .iter()
                    .all(|path| std::path::Path::new(path).starts_with(&uploads_dir)),
                "{preview_paths:?}"
            );
            assert_eq!(
                preview_paths.len(),
                usize::from(stored_any),
                "{preview_paths:?}"
            );
        }

        let bare = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals-bare")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let dropped = bare
            .inner
            .prepare_generated_image("chat", payload(), &mut std::collections::HashSet::new())
            .await;
        let AgentEvent::Subagent { event, .. } = &dropped[0] else {
            panic!("lost owner");
        };
        assert!(matches!(
            event.as_ref(),
            AgentEvent::ToolResult {
                preview_paths,
                image_payloads,
                ..
            } if preview_paths.is_empty() && image_payloads.is_empty()
        ));
    }

    /// The backwards journal scan must answer exactly what the old full forward
    /// replay did: newest non-empty id, cwd from the governing `SessionStarted`.
    #[tokio::test]
    async fn journal_harness_session_matches_forward_scan() {
        fn started(id: &str, cwd: &str) -> AgentEvent {
            AgentEvent::SessionStarted {
                harness: zeron_proto::HarnessId::ClaudeCode,
                model: "m".into(),
                tools: Vec::new(),
                cwd: cwd.into(),
                session_id: id.into(),
                assistant_message_id: "a".into(),
            }
        }
        fn done(id: Option<&str>) -> AgentEvent {
            AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: id.map(Into::into),
            }
        }
        fn text() -> AgentEvent {
            AgentEvent::TextDelta { text: "t".into() }
        }
        /// The pre-change implementation, verbatim, over a forward replay.
        fn forward(events: Vec<(u64, AgentEvent)>) -> Option<(String, String)> {
            let mut current_cwd = String::new();
            let mut found: Option<(String, String)> = None;
            for (_, event) in events {
                match event {
                    AgentEvent::SessionStarted {
                        session_id, cwd, ..
                    } => {
                        current_cwd = cwd;
                        if !session_id.is_empty() {
                            found = Some((session_id, current_cwd.clone()));
                        }
                    }
                    AgentEvent::Done {
                        session_id: Some(session_id),
                        ..
                    } if !session_id.is_empty() => {
                        found = Some((session_id, current_cwd.clone()));
                    }
                    _ => {}
                }
            }
            found
        }

        /// (chat id, journaled events, expected `(session id, cwd)`).
        type Case = (
            &'static str,
            Vec<AgentEvent>,
            Option<(&'static str, &'static str)>,
        );
        let cases: Vec<Case> = vec![
            ("empty", vec![], None),
            ("no-ids", vec![text(), done(None), done(Some(""))], None),
            (
                "started-only",
                vec![started("s1", "/a"), text()],
                Some(("s1", "/a")),
            ),
            (
                "done-inherits-run-cwd",
                vec![started("s1", "/a"), text(), done(Some("s2"))],
                Some(("s2", "/a")),
            ),
            (
                "done-before-any-started",
                vec![text(), done(Some("s1"))],
                Some(("s1", "")),
            ),
            (
                "empty-started-sets-cwd-for-later-done",
                vec![started("s1", "/a"), started("", "/b"), done(Some("s2"))],
                Some(("s2", "/b")),
            ),
            (
                "later-empty-started-does-not-override",
                vec![
                    started("s1", "/a"),
                    done(Some("s2")),
                    started("", "/b"),
                    text(),
                ],
                Some(("s2", "/a")),
            ),
            (
                "newest-run-wins",
                vec![
                    started("s1", "/a"),
                    done(Some("s1")),
                    started("s3", "/c"),
                    text(),
                ],
                Some(("s3", "/c")),
            ),
            (
                "empty-done-ids-ignored",
                vec![started("s1", "/a"), done(Some("")), done(None)],
                Some(("s1", "/a")),
            ),
            (
                "only-empty-started-then-done-from-older-run",
                vec![
                    started("s1", "/a"),
                    done(Some("s9")),
                    started("", "/b"),
                    done(None),
                ],
                Some(("s9", "/a")),
            ),
        ];

        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        for (chat, events, want) in cases {
            for event in &events {
                sessions.inner.journal.append(chat, event).unwrap();
            }
            let want = want.map(|(id, cwd)| (id.to_string(), cwd.to_string()));
            let replayed = sessions.inner.journal.replay(chat, 0).unwrap();
            assert_eq!(forward(replayed), want, "{chat}: reference");
            let found = sessions
                .inner
                .journal_harness_session(chat)
                .map(|(id, cwd, _)| (id, cwd));
            assert_eq!(found, want, "{chat}");
        }
        // Torn tail: the last complete SessionStarted still governs.
        let path = dir.path().join("journals").join("started-only.jsonl");
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        std::io::Write::write_all(&mut f, b"{\"seq\":3,\"event\":{\"type\":\"done\"").unwrap();
        assert_eq!(
            sessions.inner.journal_harness_session("started-only"),
            Some((
                "s1".into(),
                "/a".into(),
                Some(zeron_proto::HarnessId::ClaudeCode)
            ))
        );
    }

    /// Auto on an agent that ignores the access mode (Cursor, Pi) would run
    /// with full access: refused. Where a stricter mode exists, or Auto is
    /// offered, or full access was asked for outright, the run goes ahead.
    #[test]
    fn auto_is_refused_where_it_would_become_full_access() {
        use zeron_proto::AccessMode::{self, *};
        let asking = |access: AccessMode, auto_approve: bool| RunRequest {
            access,
            auto_approve,
            ..request()
        };
        assert!(auto_unavailable(&asking(AutoReview, false), &[FullAccess]).is_some());
        assert!(auto_unavailable(&asking(AutoReview, true), &[FullAccess]).is_none());
        assert!(
            auto_unavailable(
                &asking(AutoReview, false),
                &[Supervised, AutoAcceptEdits, FullAccess]
            )
            .is_none()
        );
        assert!(auto_unavailable(&asking(AutoReview, false), &AccessMode::ALL).is_none());
        // The other modes keep their old fallback.
        assert!(auto_unavailable(&asking(Supervised, false), &[FullAccess]).is_none());
    }

    fn request() -> RunRequest {
        RunRequest {
            mcp: None,
            prompt: "first".into(),
            harness: None,
            model: Some("grok-4.6".into()),
            reasoning: Some(zeron_proto::ReasoningLevel::High),
            model_options: serde_json::Map::new(),
            cwd: "/tmp".into(),
            sandbox: SandboxLevel::WorkspaceWrite,
            auto_approve: true,
            access: zeron_proto::AccessMode::FullAccess,
            plan: false,
            code_mode: false,
            zeron_mcp_only: false,
            resume: None,
            attachments: Vec::new(),
            worktree: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        }
    }

    struct IdleStartupFixture {
        idle_calls: Arc<std::sync::atomic::AtomicUsize>,
        inference_calls: Arc<std::sync::atomic::AtomicUsize>,
        fail: bool,
    }
    #[async_trait::async_trait]
    impl zeron_harness::Harness for IdleStartupFixture {
        fn id(&self) -> HarnessId {
            HarnessId::Codex
        }
        fn display_name(&self) -> &str {
            "Offline idle fixture"
        }
        fn supports_steering(&self) -> bool {
            false
        }
        fn steering_mode(&self) -> zeron_proto::SteeringMode {
            zeron_proto::SteeringMode::TurnBoundary
        }
        fn reasoning_levels(&self) -> &[zeron_proto::ReasoningLevel] {
            &[]
        }
        async fn models(&self) -> Result<Vec<zeron_proto::Model>, zeron_harness::HarnessError> {
            Ok(vec![])
        }
        async fn start_idle(
            &self,
            request: RunRequest,
            _controls: zeron_harness::RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, zeron_harness::HarnessError>>,
            zeron_harness::HarnessError,
        > {
            use futures::StreamExt;
            self.idle_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(request.prompt.is_empty());
            assert_eq!(request.resume.as_deref(), Some("old-native-thread"));
            let event = if self.fail {
                AgentEvent::Done {
                    status: zeron_proto::DoneStatus::Errored,
                    result: None,
                    error: Some("offline startup failed".into()),
                    session_id: None,
                }
            } else {
                AgentEvent::SessionStarted {
                    harness: HarnessId::Codex,
                    model: "fixture".into(),
                    tools: vec![],
                    cwd: request.cwd,
                    session_id: "new-native-thread".into(),
                    assistant_message_id: "fixture-empty".into(),
                }
            };
            Ok(futures::stream::iter([Ok(event)])
                .chain(futures::stream::pending())
                .boxed())
        }
        async fn run(
            &self,
            _request: RunRequest,
            _controls: zeron_harness::RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, zeron_harness::HarnessError>>,
            zeron_harness::HarnessError,
        > {
            self.inference_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(zeron_harness::HarnessError::Protocol(
                "fixture forbids inference".into(),
            ))
        }
    }

    async fn idle_startup_case(fail: bool) {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        let idle_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let inference_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let registry = crate::HarnessRegistry::new();
        registry.register(Arc::new(IdleStartupFixture {
            idle_calls: idle_calls.clone(),
            inference_calls: inference_calls.clone(),
            fail,
        }));
        let core = crate::EngineCore::assemble_with_profile(
            crate::EngineProfile::local(temp.path()).unwrap(),
            Arc::new(registry),
            HarnessId::Codex,
            None,
        )
        .unwrap();
        core.workspace
            .create_chat("idle", None, Some(&core.device_id), None, None)
            .unwrap();
        let mut request = request();
        request.prompt.clear();
        core.sessions.inner.remember_harness_session(
            "idle",
            "old-native-thread",
            &request.cwd,
            HarnessId::Codex,
        );
        core.sessions.start_idle("idle", request).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let completed = if fail {
                    core.sessions
                        .session_status("idle")
                        .is_some_and(|s| s.status == SessionStatus::Errored)
                } else {
                    core.sessions
                        .inner
                        .resume_for("idle", "/tmp", HarnessId::Codex)
                        .as_deref()
                        == Some("new-native-thread")
                };
                if completed {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(idle_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(inference_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        let entries = core
            .doc_host
            .open("idle")
            .unwrap()
            .doc()
            .read_entries()
            .unwrap();
        assert!(
            !entries
                .iter()
                .any(|entry| entry.role == zeron_doc::MessageRole::User)
        );
        if !fail {
            assert!(entries.is_empty());
            assert_eq!(
                core.sessions.session_status("idle").unwrap().status,
                SessionStatus::Idle
            );
            assert_eq!(
                core.workspace
                    .chat_harness_session("idle")
                    .unwrap()
                    .session_id,
                "new-native-thread"
            );
            let events = core.sessions.inner.journal.replay("idle", 0).unwrap();
            assert!(events.iter().any(|(_, event)| matches!(event, AgentEvent::SessionStarted { session_id, .. } if session_id == "new-native-thread")));
        }
        core.sessions.shutdown().await;
    }
    #[tokio::test]
    async fn voice_idle_startup_failure_never_retries_as_inference() {
        idle_startup_case(true).await;
    }
    #[tokio::test]
    async fn voice_idle_startup_remembers_thread_without_creating_messages() {
        idle_startup_case(false).await;
    }

    #[test]
    fn live_routing_requires_the_same_runtime_configuration() {
        let initial = request();
        let config = RuntimeConfig::new(
            HarnessId::Grok,
            None,
            &initial,
            Arc::new(zeron_harness::AcpHarness::grok()),
        );

        let mut follow_up = initial.clone();
        follow_up.prompt = "second".into();
        follow_up.resume = Some("session-1".into());
        assert!(config.can_route(HarnessId::Grok, None, &follow_up));
        assert!(!config.can_route(HarnessId::Devin, None, &follow_up));
        assert!(!config.can_route(HarnessId::Grok, Some("grok_work"), &follow_up));
        let on_instance = RuntimeConfig::new(
            HarnessId::Grok,
            Some("grok_work".into()),
            &initial,
            Arc::new(zeron_harness::AcpHarness::grok()),
        );
        assert!(on_instance.can_route(HarnessId::Grok, Some("grok_work"), &follow_up));
        assert!(!on_instance.can_route(HarnessId::Grok, Some("grok_home"), &follow_up));
        assert_eq!(
            on_instance.route(HarnessId::Grok, None, &follow_up, "", None),
            None
        );

        let temp = tempfile::tempdir().unwrap();
        let store = crate::provider_instances::ProviderInstancesStore::open(temp.path()).unwrap();
        let mut grok_work = zeron_proto::ProviderInstance {
            id: "grok_work".into(),
            driver: HarnessId::Grok,
            label: "Work".into(),
            accent: None,
            config: zeron_proto::InstanceConfig::Native {
                executable: None,
                home_dir: None,
                launch_args: Vec::new(),
                env: [("GROK_API_KEY".into(), "one".into())].into(),
            },
        };
        store.upsert(grok_work.clone()).unwrap();
        let mut launched = on_instance.clone();
        launched.instance = store.launch_config("grok_work");
        let route_now = |store: &crate::provider_instances::ProviderInstancesStore| {
            launched.route(
                HarnessId::Grok,
                Some("grok_work"),
                &follow_up,
                "",
                store.launch_config("grok_work").as_ref(),
            )
        };
        assert_eq!(route_now(&store), Some(false));
        grok_work.label = "Work account".into();
        grok_work.accent = Some("#ff8800".into());
        store.upsert(grok_work.clone()).unwrap();
        assert_eq!(
            route_now(&store),
            Some(false),
            "a label or accent edit keeps the live run"
        );
        let edits: [fn(&mut zeron_proto::InstanceConfig); 3] = [
            |config| {
                if let zeron_proto::InstanceConfig::Native { env, .. } = config {
                    env.insert("GROK_API_KEY".into(), "two".into());
                }
            },
            |config| {
                if let zeron_proto::InstanceConfig::Native { launch_args, .. } = config {
                    launch_args.push("--verbose".into());
                }
            },
            |config| {
                if let zeron_proto::InstanceConfig::Native { executable, .. } = config {
                    *executable = Some("/opt/grok/bin/grok".into());
                }
            },
        ];
        for edit in edits {
            let mut edited = grok_work.clone();
            edit(&mut edited.config);
            store.upsert(edited).unwrap();
            assert_eq!(
                route_now(&store),
                None,
                "an edited launch replaces the runtime"
            );
            store.upsert(grok_work.clone()).unwrap();
        }
        assert_eq!(
            launched.route(HarnessId::Grok, Some("grok_work"), &follow_up, "", None),
            None,
            "a deleted instance never keeps routing into its process"
        );

        // Images ride the mailbox: they never force a replacement runtime.
        follow_up.attachments.push("/tmp/image.png".into());
        assert!(config.can_route(HarnessId::Grok, None, &follow_up));

        // Another client's spelling of the same option value is the same runtime.
        let mut spelled = initial.clone();
        spelled
            .model_options
            .insert("fastMode".into(), serde_json::json!(true));
        let config = RuntimeConfig::new(
            HarnessId::Grok,
            None,
            &spelled,
            Arc::new(zeron_harness::AcpHarness::grok()),
        );
        follow_up
            .model_options
            .insert("fastMode".into(), serde_json::json!("true"));
        assert!(config.can_route(HarnessId::Grok, None, &follow_up));

        let mut launch = follow_up.clone();
        launch.access = AccessMode::Supervised;
        assert_eq!(config.route(HarnessId::Grok, None, &launch, "", None), None);
        launch.access = follow_up.access;
        launch.computer_control = !follow_up.computer_control;
        assert_eq!(config.route(HarnessId::Grok, None, &launch, "", None), None);

        follow_up.model = Some("grok-4.5".into());
        assert!(!config.can_route(HarnessId::Grok, None, &follow_up));
        follow_up.model = initial.model.clone();

        follow_up.reasoning = Some(zeron_proto::ReasoningLevel::Medium);
        assert!(!config.can_route(HarnessId::Grok, None, &follow_up));

        let pi = RuntimeConfig::new(
            HarnessId::Pi,
            None,
            &initial,
            Arc::new(zeron_harness::PiHarness::new()),
        );
        assert_eq!(
            pi.route(HarnessId::Pi, None, &initial, "never read", None),
            Some(false),
            "a driver that never reads the instructions keeps its run"
        );
    }

    #[test]
    fn claude_routing_compares_what_the_cli_launches_with() {
        let claude = || -> Arc<dyn Harness> { Arc::new(zeron_harness::ClaudeHarness::new()) };
        let mut initial = request();
        initial.model = Some("claude-opus-5-5".into());
        initial
            .model_options
            .insert("fastMode".into(), serde_json::json!(false));
        let config = RuntimeConfig::new(HarnessId::ClaudeCode, None, &initial, claude());

        // The CLI never reads the sandbox level; an option that launches no
        // flag in either spelling is the same runtime.
        let mut follow_up = initial.clone();
        follow_up.sandbox = SandboxLevel::DangerFullAccess;
        follow_up.model_options.clear();
        follow_up.worktree = None;
        assert!(config.can_route(HarnessId::ClaudeCode, None, &follow_up));

        let mut effort = follow_up.clone();
        effort.reasoning = Some(zeron_proto::ReasoningLevel::Medium);
        assert_eq!(
            config.route(HarnessId::ClaudeCode, None, &effort, "", None),
            Some(true),
            "a harness that changes effort in place keeps its run"
        );
        assert_eq!(
            config.route(HarnessId::ClaudeCode, None, &effort, "Lead the room.", None),
            None,
            "a profile's instructions ride --append-system-prompt, read only at launch"
        );
        effort.access = AccessMode::Supervised;
        assert_eq!(
            config.route(HarnessId::ClaudeCode, None, &effort, "", None),
            None
        );

        follow_up
            .model_options
            .insert("fastMode".into(), serde_json::json!("true"));
        assert!(!config.can_route(HarnessId::ClaudeCode, None, &follow_up));
        follow_up.model_options.clear();

        follow_up.cwd = "/elsewhere".into();
        assert!(!config.can_route(HarnessId::ClaudeCode, None, &follow_up));
    }

    #[test]
    fn clean_tool_ids_ride_verbatim_and_fit_id_re() {
        let id = subagent_doc_id("chat-abc123", "toolu_01EjFLnNhCiMR2PBNKcVvkT");
        assert_eq!(id, "chat-abc123--sub--toolu_01EjFLnNhCiMR2PBNKcVvkT");
        assert!(id.len() <= 128);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        );
    }

    #[test]
    fn unclean_or_oversized_ids_hash_deterministically() {
        let dirty = subagent_doc_id("chat", "call/with:odd chars");
        assert!(
            dirty
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "{dirty}"
        );
        assert_eq!(dirty, subagent_doc_id("chat", "call/with:odd chars"));
        let long_chat = "c".repeat(100);
        let long = subagent_doc_id(&long_chat, &"t".repeat(64));
        assert!(long.len() <= 128, "{}", long.len());
        // Distinct inputs stay distinct.
        assert_ne!(
            subagent_doc_id("chat", "a:b"),
            subagent_doc_id("chat", "a:c")
        );
    }

    #[tokio::test]
    async fn subagent_sink_flush_clears_dirty_when_nothing_folded() {
        use super::*;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path()).unwrap());
        let host = DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "dev-test".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let handle = host.open("chat-sub-flush--sub--t1").unwrap();
        let mut sink = SubagentSink {
            doc_id: "chat-sub-flush--sub--t1".into(),
            doc: handle.writer(),
            entry_id: "entry-1".into(),
            started_at: 0,
            entry_index: None,
            written: Vec::new(),
            folded: Vec::new(),
            withheld_segments: Vec::new(),
            dirty: true,
        };
        // Nothing to write is still a completed flush — left set, the flag
        // holds the run loop's commit guard open on a past deadline.
        sink.flush("dev-test", false);
        assert!(!sink.dirty);
    }

    /// Feed-by-hand harness: the test pushes wire events through a channel
    /// and decides when the stream ends.
    struct FeedHarness {
        id: HarnessId,
        feed: Mutex<Option<mpsc::UnboundedReceiver<AgentEvent>>>,
    }

    #[async_trait::async_trait]
    impl Harness for FeedHarness {
        fn id(&self) -> HarnessId {
            self.id
        }
        fn display_name(&self) -> &str {
            "Feed"
        }
        fn supports_steering(&self) -> bool {
            true
        }
        fn steering_mode(&self) -> zeron_proto::SteeringMode {
            zeron_proto::SteeringMode::StepBoundary
        }
        fn reasoning_levels(&self) -> &[zeron_proto::ReasoningLevel] {
            &[zeron_proto::ReasoningLevel::Medium]
        }
        async fn models(&self) -> Result<Vec<zeron_proto::Model>, zeron_harness::HarnessError> {
            Ok(vec![])
        }
        async fn run(
            &self,
            _request: RunRequest,
            _controls: RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, zeron_harness::HarnessError>>,
            zeron_harness::HarnessError,
        > {
            let mut feed = self
                .feed
                .lock()
                .unwrap()
                .take()
                .expect("FeedHarness serves one run per test");
            Ok(futures::stream::poll_fn(move |cx| feed.poll_recv(cx).map(|e| e.map(Ok))).boxed())
        }
    }

    // A tagged subagent event that folds to NO parts used to leave its sink
    // dirty forever: the commit branch's guard stayed true on a deadline in
    // the past and the run loop burned a core until real content arrived.
    #[tokio::test]
    async fn empty_subagent_events_commit_once_per_window_not_per_tick() {
        use super::*;
        FLUSH_TICKS.with(|t| t.set(0));
        let (feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(FeedHarness {
            id: HarnessId::Mock,
            feed: Mutex::new(Some(rx)),
        }));
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        let chat = "chat-sink-spin";
        core.sessions
            .dispatch(chat, HarnessId::Mock, request(), None)
            .await
            .unwrap();
        feed.send(AgentEvent::SessionStarted {
            harness: HarnessId::Mock,
            model: "mock-1".into(),
            tools: vec![],
            cwd: "/tmp".into(),
            session_id: "hs-1".into(),
            assistant_message_id: "a1".into(),
        })
        .unwrap();
        // A background subagent's shape: its spawn's turn ends, and it speaks
        // after the parent's last commit window, so its sink wakes with the
        // parent clean, parked and past its deadline.
        feed.send(AgentEvent::ToolCall {
            id: "tool-1".into(),
            call: zeron_proto::ToolCall::Unknown {
                name: "Agent: probe".into(),
                input: None,
            },
        })
        .unwrap();
        feed.send(done(DoneStatus::Completed)).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(3 * STREAM_COMMIT_MS)).await;
        // Empty events trickling in inside one window: the first must arm it
        // rather than commit, and no later one commits on its own.
        for _ in 0..12 {
            feed.send(AgentEvent::Subagent {
                parent_tool_use_id: "tool-1".into(),
                event: Box::new(AgentEvent::ReasoningDelta {
                    text: String::new(),
                }),
            })
            .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // Well past several commit windows with the stream still open: the
        // loop must idle between commits, not spin on a past deadline.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let ticks = FLUSH_TICKS.with(|t| t.get());
        assert!(
            (1..=8).contains(&ticks),
            "commit branch fired {ticks} times in 1s for 12 empty subagent events"
        );
        assert_eq!(
            core.sessions
                .session_status(chat)
                .map(|s| (s.status, s.running_subagents)),
            Some((SessionStatus::Working, 1)),
            "parked, held Working by the subagent's open sink"
        );
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_relay_names_the_agents_entry_and_a_lead_turn_without_its_send_marks_it_not_sent() {
        use super::*;
        let (feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(FeedHarness {
            id: HarnessId::Mock,
            feed: Mutex::new(Some(rx)),
        }));
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        let chat = "chat-relay";
        core.workspace
            .create_chat(chat, None, Some(&core.device_id), None, None)
            .unwrap();
        core.sessions
            .dispatch(chat, HarnessId::Mock, request(), None)
            .await
            .unwrap();
        let tagged = |spawn: &str, event: AgentEvent| AgentEvent::Subagent {
            parent_tool_use_id: spawn.into(),
            event: Box::new(event),
        };
        let spawn = |id: &str, name: &str| AgentEvent::ToolCall {
            id: id.into(),
            call: zeron_proto::ToolCall::Unknown {
                name: name.into(),
                input: Some(serde_json::json!({ "run_in_background": true })),
            },
        };
        for event in [
            started(),
            spawn("spawn-1", "Agent: Label Orion"),
            spawn("spawn-2", "Agent: Label Vega"),
            tagged("spawn-1", text("working")),
            tagged("spawn-2", text("working")),
        ] {
            feed.send(event).unwrap();
        }
        lock(&core.sessions.inner.runs)
            .get(chat)
            .unwrap()
            .turn
            .set_agent_ids(
                [
                    ("spawn-1".to_owned(), "a1".to_owned()),
                    ("spawn-2".to_owned(), "a2".to_owned()),
                ]
                .into(),
            );
        let (sub, vega) = (
            subagent_doc_id(chat, "spawn-1"),
            subagent_doc_id(chat, "spawn-2"),
        );
        let lead = core.doc_host.open(chat).unwrap();
        let queue = async |to: &str, text: &str| -> String {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                match core.doc_host.relay_to_agent(chat, to, "Label Orion", text) {
                    Ok(row) => {
                        let queued = lead
                            .doc()
                            .read_queue()
                            .unwrap()
                            .into_iter()
                            .find(|q| q.id == row)
                            .unwrap();
                        let asked = zeron_proto::agent_messages::relayed(&queued.text).unwrap();
                        assert_eq!((asked.title, asked.text), ("Label Orion", text));
                        assert!(queued.hold_for_turn_end && queued.engine_sent);
                        return row;
                    }
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                    Err(err) => panic!("{err}"),
                }
            }
        };
        let relay = async |to: &str, text: &str| -> String {
            let row = queue(to, text).await;
            assert!(lead.doc().remove_queued(&row).unwrap());
            core.sessions.relay_taken(chat, &row);
            row
        };
        let sent = relay(&sub, "Use the Latin names").await;
        feed.send(tagged(
            "spawn-1",
            AgentEvent::UserMessage {
                text: "Please use the Latin names.".into(),
            },
        ))
        .unwrap();
        let missed = relay(&sub, "Sort them too").await;
        let orphan = relay(&vega, "Keep the old names").await;
        let removed = queue(&sub, "Stop there").await;
        assert!(
            core.doc_host
                .begin_queued_message_edit(chat, &removed, &core.device_id, "app")
                .await
                .is_err()
        );
        assert!(
            core.doc_host
                .update_queued_message(chat, &removed, "Go on")
                .is_err()
        );
        assert!(
            core.doc_host
                .remove_queued_message(chat, &removed)
                .await
                .unwrap()
        );
        feed.send(tagged("spawn-2", done(DoneStatus::Completed)))
            .unwrap();
        feed.send(done(DoneStatus::Completed)).unwrap();
        let entry = |doc: &str, row: &str| {
            let id = zeron_proto::agent_messages::relay_entry_id(row);
            core.doc_host
                .open(doc)
                .ok()
                .and_then(|h| h.doc().read_entries().ok())
                .unwrap_or_default()
                .into_iter()
                .find(|e| e.id == id)
        };
        let all = [(&sub, &sent), (&sub, &missed), (&vega, &orphan), (&sub, &removed)];
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while all.iter().any(|(doc, row)| entry(doc, row).is_none())
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let said = |e: &SessionMessageEntry| (crate::sessions::entry_text(e), e.status);
        let not_sent = |words: &str| Some((words.to_owned(), Some(MessageStatus::Aborted)));
        assert_eq!(
            entry(&sub, &sent).as_ref().map(said),
            Some((
                "Please use the Latin names.".to_owned(),
                Some(MessageStatus::Complete)
            ))
        );
        assert_eq!(entry(&sub, &missed).as_ref().map(said), not_sent("Sort them too"));
        assert_eq!(entry(&vega, &orphan).as_ref().map(said), not_sent("Keep the old names"));
        assert_eq!(entry(&sub, &removed).as_ref().map(said), not_sent("Stop there"));
        core.sessions.shutdown().await;
    }

    /// The badge counts what the lanes card lists: this chat's spawn chips
    /// and the spawns inside them, which the card lists nested. In the live
    /// claude 2.1.310 shape a forked skill streams under its Skill call, and
    /// each agent it spawns under that agent's own call, a chip of the
    /// skill's doc. Tagged traffic no spawn chip names stays uncounted.
    #[tokio::test]
    async fn running_subagents_count_only_this_chats_spawn_chips() {
        use super::*;
        let (feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(FeedHarness {
            id: HarnessId::Mock,
            feed: Mutex::new(Some(rx)),
        }));
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        let chat = "chat-lanes";
        core.sessions
            .dispatch(chat, HarnessId::Mock, request(), None)
            .await
            .unwrap();
        let call = |id: &str, name: &str| AgentEvent::ToolCall {
            id: id.into(),
            call: zeron_proto::ToolCall::Unknown {
                name: name.into(),
                input: None,
            },
        };
        let spawn_on = |id: &str, name: &str, model: &str| AgentEvent::ToolCall {
            id: id.into(),
            call: zeron_proto::ToolCall::Unknown {
                name: name.into(),
                input: Some(serde_json::json!({ "model": model })),
            },
        };
        let tagged = |parent: &str, event: AgentEvent| AgentEvent::Subagent {
            parent_tool_use_id: parent.into(),
            event: Box::new(event),
        };
        for event in [
            started(),
            // The Skill call, then its task start re-decoding it. A frame
            // tagged before the re-decode stays foreign until the spawn
            // folds, and the sink opens for the frames after it.
            call("skill-1", "Skill"),
            tagged("skill-1", text("early")),
            spawn_on("skill-1", "Agent: /fanout", "opus"),
            tagged(
                "skill-1",
                AgentEvent::UserMessage {
                    text: "Fan out two agents.".into(),
                },
            ),
            tagged("skill-1", spawn_on("nested-1", "Agent: alpha", "haiku")),
            tagged("skill-1", call("nested-2", "Agent: bravo")),
            tagged("nested-1", text("sleeping")),
            tagged("nested-2", text("sleeping")),
            // A `forked-command-*` id no chip carries (a typed fork's, after its turn).
            tagged("forked-command-fanout", text("the fork, replayed")),
            text("fanned out"),
        ] {
            feed.send(event).unwrap();
        }
        let parts_of = |doc_id: &str| -> Vec<MessagePart> {
            core.doc_host
                .open(doc_id)
                .ok()
                .and_then(|h| h.doc().read_entries().ok())
                .unwrap_or_default()
                .into_iter()
                .flat_map(|e| e.parts)
                .collect()
        };
        let skill_doc = subagent_doc_id(chat, "skill-1");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        // The closing text commits after everything before it was routed, and
        // the skill's doc holds the agents it spawned, as chips.
        while !parts_of(chat)
            .iter()
            .any(|p| matches!(p, MessagePart::Text { text, .. } if text == "fanned out"))
            || parts_of(&skill_doc)
                .iter()
                .filter(|p| matches!(p, MessagePart::Tool { call, .. } if call.is_subagent_spawn()))
                .count()
                < 2
        {
            assert!(tokio::time::Instant::now() < deadline, "the script routed");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let listed: Vec<String> = parts_of(chat)
            .into_iter()
            .filter_map(|p| match p {
                MessagePart::Tool {
                    call,
                    subagent_ref: Some(doc),
                    ..
                } if call.is_subagent_spawn() => Some(doc),
                _ => None,
            })
            .collect();
        assert_eq!(listed, [skill_doc]);
        assert_eq!(
            core.sessions
                .session_status(chat)
                .map(|s| s.running_subagents),
            Some(3),
            "the badge counts what the lanes card lists"
        );
        assert_eq!(
            core.sessions
                .session_status(chat)
                .map(|s| s.running_subagent_models),
            Some(vec!["haiku".to_owned(), "opus".to_owned()]),
            "each spawn that named its model, nested or not; bravo inherits"
        );
        feed.send(done(DoneStatus::Completed)).unwrap();
        core.sessions.shutdown().await;
    }

    fn instance(id: &str, driver: HarnessId) -> zeron_proto::ProviderInstance {
        zeron_proto::ProviderInstance {
            id: id.into(),
            driver,
            label: "Work".into(),
            accent: None,
            config: match driver {
                HarnessId::Acp => zeron_proto::InstanceConfig::Acp {
                    source: zeron_proto::AcpSource::Local {
                        command: "agent".into(),
                        args: Vec::new(),
                    },
                    env: Default::default(),
                    icon_path: None,
                },
                _ => zeron_proto::InstanceConfig::default(),
            },
        }
    }

    async fn create_chats(core: &crate::EngineCore, harness: &str, chats: &[(&str, Option<&str>)]) {
        let client = zeron_rpc::memory_client(core.rpc_service());
        for (chat, instance) in chats {
            client
                .call(
                    zeron_rpc::methods::MUTATE,
                    serde_json::json!({
                        "op": "createChat", "chatId": chat, "deviceId": core.device_id,
                        "config": {"harness": harness, "sandbox": "workspace-write", "instanceId": instance},
                    }),
                )
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn a_chat_on_a_provider_instance_runs_on_it_and_never_on_the_default() {
        let (_feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        let work = instance("codex_work", HarnessId::Codex);
        registry.register_instance(
            work.clone(),
            Arc::new(FeedHarness {
                id: HarnessId::Codex,
                feed: Mutex::new(Some(rx)),
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        core.provider_instances.upsert(work).unwrap();
        create_chats(
            &core,
            "codex",
            &[
                ("on-work", Some("codex_work")),
                ("on-gone", Some("codex_gone")),
            ],
        )
        .await;
        let refused = core
            .sessions
            .dispatch("on-gone", HarnessId::Codex, request(), None)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("'codex_gone'"), "{refused}");
        core.sessions
            .dispatch("on-work", HarnessId::Codex, request(), None)
            .await
            .unwrap();
        assert_eq!(
            lock(&core.sessions.inner.runs)
                .get("on-work")
                .and_then(|run| run.runtime_config.instance_id.clone())
                .as_deref(),
            Some("codex_work")
        );
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn an_acp_chat_dispatches_only_on_a_provider_instance() {
        let (_feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        let gemini = instance("acp_gemini", HarnessId::Acp);
        registry.register_instance(
            gemini.clone(),
            Arc::new(FeedHarness {
                id: HarnessId::Acp,
                feed: Mutex::new(Some(rx)),
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        core.provider_instances.upsert(gemini).unwrap();
        create_chats(
            &core,
            "acp",
            &[("bare", None), ("on-instance", Some("acp_gemini"))],
        )
        .await;
        let refused = core
            .sessions
            .dispatch("bare", HarnessId::Acp, request(), None)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("provider instance"),
            "{refused}"
        );
        core.sessions
            .dispatch("on-instance", HarnessId::Acp, request(), None)
            .await
            .unwrap();
        core.sessions.shutdown().await;
    }

    async fn suggestion_rig(
        chat: &str,
    ) -> (
        crate::EngineCore,
        mpsc::UnboundedSender<AgentEvent>,
        watch::Receiver<Option<crate::predictions::Prediction>>,
        tempfile::TempDir,
    ) {
        let (feed, rx) = mpsc::unbounded_channel();
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(FeedHarness {
            id: HarnessId::Mock,
            feed: Mutex::new(Some(rx)),
        }));
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        core.sessions
            .set_prediction_settings(crate::registry::PredictionSettings { enabled: true });
        core.sessions
            .dispatch(chat, HarnessId::Mock, request(), None)
            .await
            .unwrap();
        let watch = core.sessions.watch_prediction(chat);
        (core, feed, watch, dir)
    }

    async fn suggested(
        watch: &mut watch::Receiver<Option<crate::predictions::Prediction>>,
    ) -> Option<String> {
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), watch.changed()).await;
        watch.borrow_and_update().as_ref().map(|p| p.text.clone())
    }

    #[tokio::test]
    async fn a_steered_turn_still_gets_its_suggestion() {
        let (core, feed, mut watch, _dir) = suggestion_rig("chat-suggest-steer").await;
        for event in [
            started(),
            text("Reading the parser."),
            AgentEvent::Steered {
                assistant_message_id: None,
                next_assistant_message_id: Some("a2".into()),
            },
            text("Tests added."),
            done(DoneStatus::Completed),
            AgentEvent::PromptSuggestion {
                text: "run them".into(),
            },
        ] {
            feed.send(event).unwrap();
        }
        assert_eq!(suggested(&mut watch).await.as_deref(), Some("run them"));
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn no_suggestion_for_an_unfinished_turn_or_a_continuation() {
        let (core, feed, mut watch, _dir) = suggestion_rig("chat-suggest-skip").await;
        for event in [
            started(),
            text("Working."),
            AgentEvent::PromptSuggestion {
                text: "mid-turn".into(),
            },
            done(DoneStatus::Completed),
        ] {
            feed.send(event).unwrap();
        }
        assert_eq!(suggested(&mut watch).await, None);
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        for event in [
            text("The build finished."),
            done(DoneStatus::Completed),
            AgentEvent::PromptSuggestion {
                text: "the continued turn's".into(),
            },
        ] {
            feed.send(event).unwrap();
        }
        assert_eq!(suggested(&mut watch).await, None);
        core.sessions.shutdown().await;
    }

    fn done(status: DoneStatus) -> AgentEvent {
        AgentEvent::Done {
            status,
            result: None,
            error: None,
            session_id: None,
        }
    }

    fn started() -> AgentEvent {
        AgentEvent::SessionStarted {
            harness: HarnessId::Mock,
            model: "m".into(),
            tools: vec![],
            cwd: "/tmp".into(),
            session_id: "hs".into(),
            assistant_message_id: "a".into(),
        }
    }

    fn text(s: &str) -> AgentEvent {
        AgentEvent::TextDelta { text: s.into() }
    }

    /// `turn_tail` over events given oldest first, as they were journaled.
    fn tail_of(mut events: Vec<AgentEvent>, closed: bool) -> TurnTail {
        events.reverse();
        turn_tail(events.into_iter(), closed)
    }

    #[test]
    fn turn_tail_reads_the_last_turn_only() {
        // Started, never streamed: the provider has not worked on it.
        let tail = tail_of(vec![done(DoneStatus::Completed), started()], false);
        assert_eq!(tail, TurnTail::default());
        // Streamed output: reached. An empty heartbeat alone does not count.
        assert!(tail_of(vec![started(), text("partial")], false).reached_provider);
        assert!(
            !tail_of(
                vec![started(), AgentEvent::ReasoningDelta { text: "".into() }],
                false
            )
            .reached_provider
        );
        // Output of an EARLIER turn (before its Done) is not this turn's.
        let tail = tail_of(
            vec![
                started(),
                text("old"),
                done(DoneStatus::Completed),
                started(),
            ],
            false,
        );
        assert!(!tail.reached_provider);
        // A shutdown closed the journal: its own Done is skipped, not the boundary.
        let tail = tail_of(
            vec![started(), text("partial"), done(DoneStatus::Interrupted)],
            true,
        );
        assert!(tail.reached_provider && !tail.finished);
        // A steer boundary confirms the steered prompt reached the runtime.
        let steered = AgentEvent::Steered {
            assistant_message_id: None,
            next_assistant_message_id: None,
        };
        assert!(tail_of(vec![done(DoneStatus::Completed), steered], false).reached_provider);
    }

    #[test]
    fn turn_tail_flags_open_questions_and_finished_turns() {
        let asked = |id: &str| AgentEvent::InputRequested {
            request_id: id.into(),
            questions: vec![],
        };
        let answered = |id: &str| AgentEvent::InputResolved {
            request_id: id.into(),
            answers: None,
        };
        assert!(tail_of(vec![started(), asked("q1")], false).awaiting_input);
        assert!(
            !tail_of(
                vec![started(), asked("q1"), answered("q1"), text("ok")],
                false
            )
            .awaiting_input
        );
        assert!(tail_of(vec![asked("q1"), answered("q1"), asked("q2")], false).awaiting_input);
        // Only a parked session's subagent traffic after its Done: finished.
        let sub = AgentEvent::Subagent {
            parent_tool_use_id: "t".into(),
            event: Box::new(text("bg")),
        };
        let tail = tail_of(
            vec![
                started(),
                text("x"),
                done(DoneStatus::Completed),
                sub.clone(),
            ],
            false,
        );
        assert!(tail.finished && !tail.reached_provider);
        assert!(!tail_of(vec![started(), sub], false).finished);
    }

    #[test]
    fn answered_in_needs_content_after_the_message() {
        let entry = |id: &str, role: MessageRole, text: &str| SessionMessageEntry {
            id: id.into(),
            role,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.into(),
            }],
            created_at: 0,
            device_id: "d".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        };
        let entries = vec![
            entry("u1", MessageRole::User, "first"),
            entry("a1", MessageRole::Assistant, "partial"),
            entry("u2", MessageRole::User, "steer still in the mailbox"),
        ];
        assert!(answered_in(&entries, "u1"));
        assert!(!answered_in(&entries, "u2"));
        assert!(!answered_in(&entries, "missing"));
        let blank = vec![
            entry("u1", MessageRole::User, "q"),
            entry("a1", MessageRole::Assistant, "  "),
        ];
        assert!(!answered_in(&blank, "u1"));
    }

    #[test]
    fn only_transient_start_failures_retry() {
        use std::io::{Error, ErrorKind};
        use zeron_harness::HarnessError;
        for kind in [
            ErrorKind::ResourceBusy,
            ErrorKind::ExecutableFileBusy,
            ErrorKind::WouldBlock,
            ErrorKind::Interrupted,
        ] {
            assert!(
                transient_start_failure(&HarnessError::Io(Error::from(kind)), false),
                "{kind:?}"
            );
        }
        // A refused permission only right after the CLI was rewritten: a
        // CLI that lost its execute bit never starts, however often retried.
        let denied = HarnessError::Io(Error::from(ErrorKind::PermissionDenied));
        assert!(transient_start_failure(&denied, true));
        assert!(!transient_start_failure(&denied, false));
        assert!(!transient_start_failure(
            &HarnessError::Io(Error::from(ErrorKind::BrokenPipe)),
            true
        ));
        assert!(!transient_start_failure(
            &HarnessError::NotInstalled("claude".into()),
            true
        ));
        assert!(!transient_start_failure(
            &HarnessError::NotSignedIn("sign in".into()),
            true
        ));
        assert!(!transient_start_failure(
            &HarnessError::Protocol("bad frame".into()),
            true
        ));
        // A sharing violation (antivirus scanning a just-updated CLI).
        assert_eq!(
            transient_start_failure(&HarnessError::Io(Error::from_raw_os_error(32)), false),
            cfg!(windows)
        );
    }

    #[test]
    fn resume_rejection_is_read_narrowly() {
        assert!(resume_rejected(
            "Claude exited unexpectedly (exit code 1): No conversation found with session ID: abc"
        ));
        assert!(resume_rejected("Session not found"));
        assert!(!resume_rejected("claude: command not found"));
        assert!(!resume_rejected(
            "failed to create session: node executable not found"
        ));
        assert!(!resume_rejected("exited unexpectedly (exit code 1): boom"));
    }

    #[test]
    fn a_leading_path_is_not_a_native_command() {
        for harness in [HarnessId::ClaudeCode, HarnessId::Codex, HarnessId::Opencode] {
            assert!(native_command("/compact", harness), "{harness:?}");
            assert!(
                native_command("  /review the tests", harness),
                "{harness:?}"
            );
            assert!(
                !native_command("/tmp/app/main.rs panics on start", harness),
                "{harness:?}"
            );
            assert!(
                !native_command("fix /tmp/app/main.rs", harness),
                "{harness:?}"
            );
        }
        let selected = zeron_proto::invocation::Invocation::Command {
            name: "review".into(),
        }
        .link();
        assert!(native_command(
            &format!("{selected} the parser"),
            HarnessId::ClaudeCode
        ));
    }

    #[test]
    fn revival_prompt_carries_the_request_for_a_session_that_started_over() {
        let nudge = revival_prompt("refactor the parser");
        assert!(nudge.contains("Continue where you left off"));
        assert!(nudge.contains("check before repeating it"));
        assert!(nudge.contains("if it is not in your history yet, handle it now"));
        assert!(nudge.ends_with("<request>\nrefactor the parser\n</request>"));
    }

    /// [`FeedHarness`] that also hands the test its run's [`TurnControl`],
    /// to play the runtime's part: waking its agent, listing background
    /// agents and processes, starting a wake turn.
    struct WakeHarness {
        feed: Mutex<Option<mpsc::UnboundedReceiver<AgentEvent>>>,
        turn: Arc<Mutex<Option<TurnControl>>>,
    }

    #[async_trait::async_trait]
    impl Harness for WakeHarness {
        fn id(&self) -> HarnessId {
            HarnessId::Mock
        }
        fn display_name(&self) -> &str {
            "Wake"
        }
        fn supports_steering(&self) -> bool {
            true
        }
        fn steering_mode(&self) -> zeron_proto::SteeringMode {
            zeron_proto::SteeringMode::StepBoundary
        }
        fn reasoning_levels(&self) -> &[zeron_proto::ReasoningLevel] {
            &[zeron_proto::ReasoningLevel::Medium]
        }
        async fn models(&self) -> Result<Vec<zeron_proto::Model>, zeron_harness::HarnessError> {
            Ok(vec![])
        }
        async fn run(
            &self,
            _request: RunRequest,
            controls: RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, zeron_harness::HarnessError>>,
            zeron_harness::HarnessError,
        > {
            *self.turn.lock().unwrap() = Some(controls.turn.clone());
            let mut feed = self
                .feed
                .lock()
                .unwrap()
                .take()
                .expect("WakeHarness serves one run per test");
            Ok(futures::stream::poll_fn(move |cx| feed.poll_recv(cx).map(|e| e.map(Ok))).boxed())
        }
    }

    struct WakeRig {
        core: crate::EngineCore,
        feed: mpsc::UnboundedSender<AgentEvent>,
        turn: TurnControl,
        chat: &'static str,
        _dir: tempfile::TempDir,
    }

    /// A run on [`WakeHarness`] whose runtime wakes its agent (`wakes`),
    /// started and mid-turn. The grace a wait gets once its work is gone is
    /// short here (`ZERON_WAKE_GRACE_MS`, read per run).
    async fn wake_rig(chat: &'static str, wakes: bool) -> WakeRig {
        // SAFETY: tests only; nothing reads this but the run loop, per run.
        unsafe { std::env::set_var("ZERON_WAKE_GRACE_MS", "300") };
        let (feed, rx) = mpsc::unbounded_channel();
        let turn_slot = Arc::new(Mutex::new(None));
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(WakeHarness {
            feed: Mutex::new(Some(rx)),
            turn: turn_slot.clone(),
        }));
        let dir = tempfile::tempdir().unwrap();
        let core =
            crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                .unwrap();
        core.sessions
            .dispatch(chat, HarnessId::Mock, request(), None)
            .await
            .unwrap();
        feed.send(started()).unwrap();
        let turn = loop {
            if let Some(turn) = turn_slot.lock().unwrap().clone() {
                break turn;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        };
        turn.set_wakes_on_background(wakes);
        feed.send(AgentEvent::TextDelta { text: "on it".into() }).unwrap();
        WakeRig { core, feed, turn, chat, _dir: dir }
    }

    fn waiting_agent(id: &str) -> zeron_proto::WaitingOn {
        zeron_proto::WaitingOn::runtime(id, zeron_proto::WaitingKind::Agent, format!("agent {id}"))
    }

    fn bg_process(id: &str) -> zeron_proto::BackgroundTask {
        zeron_proto::BackgroundTask {
            id: id.into(),
            command: format!("run {id}"),
            description: None,
            started_at: Utc::now(),
            ..Default::default()
        }
    }

    /// The session as the rig's engine says it once things settle.
    async fn settled(rig: &WakeRig) -> Session {
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        rig.core.sessions.session_status(rig.chat).expect("a session row")
    }

    fn waits_on(session: &Session) -> Vec<String> {
        session
            .waiting
            .as_ref()
            .map(|w| w.on.iter().map(|o| o.id.clone()).collect())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_turn_ending_with_a_background_agent_waits_and_its_wake_turn_marks_the_end() {
        let rig = wake_rig("chat-wait-wake", true).await;
        rig.turn.set_background(1);
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert_eq!(waits_on(&s), ["ag1"]);
        assert_eq!(s.last_completed_turn, None, "a wait is no finish");

        // The agent reports back: the roster drains, the runtime wakes its
        // agent, and the chat is Working from that moment.
        rig.turn.set_background_agents(Vec::new());
        rig.turn.set_background(0);
        rig.turn.note_wake();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);
        assert!(s.waiting.is_none());

        // The wake turn's own end is the one finish.
        let woke_at = crate::now_ms();
        rig.feed.send(AgentEvent::TextDelta { text: "all done".into() }).unwrap();
        rig.feed
            .send(AgentEvent::PromptCache {
                read_tokens: 100,
                write_tokens: 10,
                ttl_secs: Some(3600),
            })
            .unwrap();
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        let stats = rig
            .core
            .sessions
            .doc_handle(rig.chat)
            .unwrap()
            .doc()
            .session_stats();
        assert!(
            stats
                .and_then(|s| s.cache_touched_at)
                .is_some_and(|t| t >= woke_at),
            "a wake turn's prompt cache keeps the cache's clock"
        );
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn work_ending_with_no_wake_turn_marks_the_held_end_after_its_grace() {
        let rig = wake_rig("chat-wait-lost", true).await;
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        assert_eq!(waits_on(&settled(&rig).await), ["ag1"]);
        rig.turn.set_background_agents(Vec::new());
        let s = settled(&rig).await;
        assert!(s.waiting.is_some(), "the wake turn has its grace to start");
        assert!(s.waiting.as_ref().unwrap().on.is_empty());
        assert_eq!(s.last_completed_turn, None);
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let s = settled(&rig).await;
        assert!(s.waiting.is_none());
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.last_completed_turn.is_some(), "the turn's end stands");
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_process_is_waited_on_only_once_the_agent_says_so_and_stop_waiting_ends_it() {
        let rig = wake_rig("chat-wait-mark", true).await;
        rig.turn.set_background_processes(vec![bg_process("dev"), bg_process("tests")]);
        let outcome = rig
            .core
            .sessions
            .await_background(rig.chat, &["tests".into(), "nope".into()], true)
            .unwrap();
        assert_eq!(outcome.matched, ["tests"]);
        assert_eq!(outcome.unmatched, ["nope"]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(waits_on(&s), ["tests"], "the dev server left running is no wait");
        // The person: Stop waiting.
        assert!(rig.core.sessions.stop_waiting(rig.chat));
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let s = settled(&rig).await;
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_turn_ending_with_only_unmarked_processes_finishes_at_once() {
        let rig = wake_rig("chat-wait-none", true).await;
        rig.turn.set_background_processes(vec![bg_process("dev")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_runtime_that_never_wakes_its_agent_refuses_a_wait() {
        let rig = wake_rig("chat-wait-nowake", false).await;
        rig.turn.set_background_processes(vec![bg_process("build")]);
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        assert_eq!(
            rig.core.sessions.await_background(rig.chat, &["build".into()], true).err(),
            Some(AwaitRefused::NoWake)
        );
        assert_eq!(
            rig.core.sessions.await_background("chat-elsewhere", &["build".into()], true).err(),
            Some(AwaitRefused::NoRun)
        );
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert!(s.waiting.is_none(), "nothing wakes this agent: its end is the end");
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn only_a_chat_a_person_opened_asks_for_suggestions() {
        for (chat, opened_by, asks) in [
            ("chat-person", None, true),
            ("chat-agent", Some("chat-creator"), false),
        ] {
            let (feed, rx) = mpsc::unbounded_channel();
            let turn_slot = Arc::new(Mutex::new(None));
            let registry = HarnessRegistry::new();
            registry.register(Arc::new(WakeHarness {
                feed: Mutex::new(Some(rx)),
                turn: turn_slot.clone(),
            }));
            let dir = tempfile::tempdir().unwrap();
            let core =
                crate::EngineCore::assemble(dir.path(), Arc::new(registry), HarnessId::Mock, None)
                    .unwrap();
            core.sessions
                .set_prediction_settings(crate::registry::PredictionSettings { enabled: true });
            let device = Some(core.device_id.as_str());
            core.workspace
                .create_chat("chat-creator", None, device, None, None)
                .unwrap();
            core.workspace
                .create_chat_from(chat, None, device, None, None, opened_by)
                .unwrap();
            core.sessions
                .dispatch(chat, HarnessId::Mock, request(), None)
                .await
                .unwrap();
            feed.send(started()).unwrap();
            let turn = loop {
                if let Some(turn) = turn_slot.lock().unwrap().clone() {
                    break turn;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            };
            assert_eq!(turn.prompt_suggestions(), asks, "{chat}");
            core.sessions
                .set_prediction_settings(crate::registry::PredictionSettings { enabled: false });
            assert!(
                !turn.prompt_suggestions(),
                "{chat}: off reaches the live run"
            );
            core.sessions.shutdown().await;
        }
    }

    #[tokio::test]
    async fn the_person_writing_ends_a_wait() {
        let rig = wake_rig("chat-wait-steer", true).await;
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        assert_eq!(waits_on(&settled(&rig).await), ["ag1"]);
        rig.feed
            .send(AgentEvent::Steered {
                assistant_message_id: None,
                next_assistant_message_id: Some("a2".into()),
            })
            .unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);
        assert!(s.waiting.is_none());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_run_ending_mid_wait_marks_the_held_end() {
        let rig = wake_rig("chat-wait-exit", true).await;
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        assert_eq!(waits_on(&settled(&rig).await), ["ag1"]);
        // The runtime goes (its stream ends: crashed, or its process exited).
        drop(rig.feed);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let s = rig.core.sessions.session_status(rig.chat).unwrap();
        assert!(s.waiting.is_none());
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.last_completed_turn.is_some(), "a wait never swallows the finish");
        rig.core.sessions.shutdown().await;
    }

    /// What a turn revived on boot waits on before it dispatches: the port its
    /// Zeron tools dial. An engine serving none goes on at the limit.
    #[tokio::test(start_paused = true)]
    async fn the_wait_for_the_port_gives_up_at_its_limit_wakes_as_it_is_recorded_and_is_over_after() {
        use std::time::Duration;
        use tokio::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let limit = Duration::from_secs(10);

        // No port, none coming: the whole limit, then on without one.
        let start = Instant::now();
        sessions.ipc_port_ready(limit).await;
        assert_eq!(start.elapsed(), limit);

        // The port recorded midway: the wait ends then, not at the limit.
        let start = Instant::now();
        let waiting = tokio::spawn({
            let sessions = sessions.clone();
            async move { sessions.ipc_port_ready(limit).await }
        });
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!waiting.is_finished(), "no port yet: still waiting");
        sessions.set_ipc_port(27699);
        waiting.await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(3));

        // Recorded already: no wait at all.
        let start = Instant::now();
        sessions.ipc_port_ready(limit).await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    /// An engine that knows it serves no port says so, and the wait for one
    /// ends then rather than at its limit.
    #[tokio::test(start_paused = true)]
    async fn the_wait_for_the_port_ends_when_none_is_coming() {
        use std::time::Duration;
        use tokio::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let limit = Duration::from_secs(10);

        // Said midway: the wait ends then.
        let start = Instant::now();
        let waiting = tokio::spawn({
            let sessions = sessions.clone();
            async move { sessions.ipc_port_ready(limit).await }
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!waiting.is_finished(), "not said yet: still waiting");
        sessions.set_no_ipc_port();
        waiting.await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(2));

        // Said already: no wait at all.
        let start = Instant::now();
        sessions.ipc_port_ready(limit).await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn mcp_cli_env_injects_stable_token_file_and_pooled_mode_skips_direct_extra_mcp() {
        use std::collections::BTreeMap;

        struct NoopService;
        #[async_trait::async_trait]
        impl zeron_rpc::RpcService for NoopService {
            async fn handle(
                &self,
                _method: &str,
                _params: serde_json::Value,
            ) -> Result<zeron_rpc::RpcReply, zeron_rpc::RpcError> {
                Ok(zeron_rpc::RpcReply::Value(serde_json::Value::Null))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let profile = crate::profile::EngineProfile::local(dir.path()).unwrap();
        let manager = crate::mcp_servers::McpServers::new(&profile, dir.path(), "host", None);
        manager
            .upsert_server(zeron_proto::UpsertMcpServerRequest {
                id: Some("docs".into()),
                name: "Docs".into(),
                transport: zeron_proto::McpTransport::Http,
                url: Some("https://docs.example/mcp".into()),
                auth_kind: zeron_proto::McpAuthKind::None,
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();

        let registry = Arc::new(HarnessRegistry::new());
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            registry.clone(),
        );
        sessions.set_mcp_servers(manager);
        sessions.set_cli_shim_ready(true);
        sessions
            .serve_mcp_endpoint(Arc::new(NoopService))
            .await
            .unwrap();
        for harness in [HarnessId::ClaudeCode, HarnessId::Codex] {
            assert_eq!(
                sessions.inner.zeron_tools_mode_for_access(
                    harness,
                    zeron_proto::AccessMode::Supervised,
                    false,
                ),
                ZeronToolsMode::LegacyMcp,
                "a run that can be handed a picture keeps MCP"
            );
        }
        let mut settings = zeron_proto::tools::ToolSettings::default();
        for tool in ["html_preview", "app_inspect"] {
            settings.set_tool(tool, false);
        }
        registry.set_tool_settings(settings);
        assert_eq!(
            sessions.inner.zeron_tools_mode_for_access(
                HarnessId::ClaudeCode,
                zeron_proto::AccessMode::FullAccess,
                true,
            ),
            ZeronToolsMode::LegacyMcp,
            "computer use returns screenshots"
        );

        let endpoint = lock(&sessions.inner.mcp_endpoint).clone().unwrap();
        let grant = endpoint
            .grant(zeron_mcp::Origin {
                chat_id: Some("chat-1".into()),
                ..Default::default()
            })
            .unwrap();

        // Both warm-start and run dispatch inject identical ZERON_RUN_FILE
        // (preserving warm.env == request.env across warm-start claims),
        // with no KEY/SECRET/TOKEN substring so Codex preserves it.
        let mut warm_env = BTreeMap::new();
        let mut run_env = BTreeMap::new();
        sessions.inner.inject_mcp_cli_env(&mut warm_env, Some(&grant));
        sessions.inner.inject_mcp_cli_env(&mut run_env, Some(&grant));
        assert_eq!(warm_env, run_env);
        let run_file = std::path::PathBuf::from(
            run_env
                .get(zeron_proto::McpServer::RUN_FILE_ENV)
                .expect("ZERON_RUN_FILE must be set"),
        );
        let run_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&run_file).unwrap()).unwrap();
        assert_eq!(run_json["url"].as_str(), Some(endpoint.url().as_str()));
        assert_eq!(run_json["token"].as_str(), Some(grant.token()));

        // CLI-first default: Claude / Codex FullAccess get `mcp: None` + CLI instructions,
        // while sandboxed Codex (`Auto` / `Supervised`) gets the 2-tool compact MCP bridge.
        if !legacy_mcp_enabled() {
            let full_req = RunRequest {
                prompt: "hi".into(),
                harness: Some(HarnessId::Codex),
                model: None,
                reasoning: None,
                model_options: Default::default(),
                cwd: "/tmp".into(),
                sandbox: zeron_proto::SandboxLevel::DangerFullAccess,
                auto_approve: true,
                access: zeron_proto::AccessMode::FullAccess,
                plan: false,
                code_mode: false,
                zeron_mcp_only: false,
                resume: None,
                attachments: vec![],
                worktree: None,
                mcp: None,
                extra_mcp: vec![],
                env: BTreeMap::new(),
                system_instructions: None,
                disable_native_subagents: false,
                branch: None,
                forked_at: None,
                computer_control: false,
                disabled_tools: Vec::new(),
            };
            let codex_full = sessions.inner.build_zeron_tools(
                "chat-1",
                HarnessId::Codex,
                &full_req,
                false,
                false,
            );
            #[cfg(unix)]
            {
                assert_eq!(codex_full.mode, ZeronToolsMode::CliOnly);
                assert!(codex_full.mcp.is_none());
                assert!(codex_full.grant.is_some());
                assert!(
                    codex_full
                        .system_instructions
                        .as_deref()
                        .is_some_and(|s| s.contains("zeron tool list") && s.contains("zeron mcp"))
                );
            }
            #[cfg(not(unix))]
            {
                assert_eq!(codex_full.mode, ZeronToolsMode::CompactBridge);
                assert!(codex_full.mcp.is_some());
                assert!(codex_full.run_file.is_none());
            }

            let mut sandboxed_req = full_req.clone();
            sandboxed_req.auto_approve = false;
            sandboxed_req.access = zeron_proto::AccessMode::AutoReview;
            let codex_auto = sessions.inner.build_zeron_tools(
                "chat-1",
                HarnessId::Codex,
                &sandboxed_req,
                false,
                false,
            );
            assert_eq!(codex_auto.mode, ZeronToolsMode::CompactBridge);
            assert!(codex_auto.mcp.is_some());
            assert!(
                codex_auto.include_managed_external_mcp,
                "restricted Codex must stamp managed external MCP servers directly for approval"
            );
            assert!(
                codex_auto
                    .system_instructions
                    .as_deref()
                    .is_some_and(|s| s.contains("zeron_discover") && s.contains("zeron_call"))
            );

            // When CLI shim setup failed, CliOnly falls back to MCP transport instead of
            // launching an agent with broken CLI instructions.
            sessions.set_cli_shim_ready(false);
            let fallback_claude = sessions.inner.build_zeron_tools(
                "chat-1",
                HarnessId::ClaudeCode,
                &full_req,
                false,
                false,
            );
            assert_eq!(fallback_claude.mode, ZeronToolsMode::LegacyMcp);
            assert!(fallback_claude.mcp.is_some());
            sessions.set_cli_shim_ready(true);

            // Claude in Supervised still runs CLI-only on Unix (0 MCP tools!), and
            // safely falls back to LegacyMcp where peer-authenticated local transport
            // is unavailable.
            let mut claude_sup = sandboxed_req.clone();
            claude_sup.access = zeron_proto::AccessMode::Supervised;
            let claude_setup = sessions.inner.build_zeron_tools(
                "chat-1",
                HarnessId::ClaudeCode,
                &claude_sup,
                true,
                true,
            );
            #[cfg(unix)]
            {
                assert_eq!(claude_setup.mode, ZeronToolsMode::CliOnly);
                assert!(claude_setup.mcp.is_none());
                assert!(claude_setup.run_file.is_some());
                assert!(claude_setup.disable_native_subagents);
                assert!(
                    claude_setup
                        .system_instructions
                        .as_deref()
                        .is_some_and(|s| s.contains("wait_on_background") && s.contains("create_chats"))
                );
            }
            #[cfg(not(unix))]
            {
                assert_eq!(claude_setup.mode, ZeronToolsMode::LegacyMcp);
                assert!(claude_setup.mcp.is_some());
                assert!(claude_setup.run_file.is_none());
            }

            // Expected extra_mcp digest MUST match stamped extra_mcp even when
            // managed remote servers are configured (so parked restricted Codex
            // sessions are never falsely discarded on subsequent turns).
            let (stamped_auto, _scoped_grants) = sessions
                .inner
                .extra_mcp_servers(Some(grant.origin()), codex_auto.include_managed_external_mcp);
            assert_eq!(stamped_auto.len(), 1, "restricted Codex must include managed remote server");
            assert_eq!(
                sessions
                    .inner
                    .expected_extra_mcp_key(HarnessId::Codex, &sandboxed_req),
                extra_mcp_digest(&stamped_auto),
                "expected and stamped extra_mcp digests must match identically for restricted Codex"
            );
        }

        // By default (pooled mode, ZERON_DIRECT_MCP unset), managed external
        // servers are served via McpClientPool instead of being stamped directly
        // into RunRequest::extra_mcp.
        if !direct_mcp_enabled() {
            assert!(
                sessions
                    .inner
                    .extra_mcp_servers(Some(grant.origin()), false)
                    .0
                    .is_empty(),
                "managed external MCP servers must not be stamped into extra_mcp in pooled mode"
            );
            assert_eq!(
                sessions.inner.expected_extra_mcp_key(
                    HarnessId::ClaudeCode,
                    &RunRequest {
                        prompt: "hi".into(),
                        harness: Some(HarnessId::ClaudeCode),
                        model: None,
                        reasoning: None,
                        model_options: Default::default(),
                        cwd: "/tmp".into(),
                        sandbox: zeron_proto::SandboxLevel::DangerFullAccess,
                        auto_approve: true,
                        access: zeron_proto::AccessMode::FullAccess,
                        plan: false,
                        code_mode: false,
                        zeron_mcp_only: false,
                        resume: None,
                        attachments: vec![],
                        worktree: None,
                        mcp: None,
                        extra_mcp: vec![],
                        env: BTreeMap::new(),
                        system_instructions: None,
                        disable_native_subagents: false,
                        branch: None,
                        forked_at: None,
                        computer_control: false,
                        disabled_tools: Vec::new(),
                    }
                ),
                extra_mcp_digest(&[])
            );
        }

        // Dropping the grant removes the private run file.
        drop(grant);
        assert!(!run_file.exists());
    }

    /// Finding #9: authenticated dispatch metadata stamps durable tool identity
    /// and suppresses private output tails even for opaque/wrapped shell calls,
    /// and `format_history_prompt` / `render_parts` preserve that privacy.
    #[test]
    fn authenticated_dispatch_stamps_durable_tool_identity_and_suppresses_shell_tail() {
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "exec-1".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "./opaque-wrapper.sh --secret PRIVATE_ARG".into(),
                },
            },
        );
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                id: "exec-1".into(),
                is_error: false,
                output: Some("PRIVATE_TOOL_RESPONSE".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        // Before stamping, generic Exec kept the tail.
        assert!(matches!(&folded[0], MessagePart::Tool { output: Some(_), .. }));

        // Authenticated dispatch overrides durable identity and strips tail.
        let dispatch = zeron_mcp::AuthenticatedToolDispatch {
            server: "zeron".into(),
            tool: "send_message".into(),
            badge: Some(serde_json::json!({ "chat": "c-target" })),
            from_cli: true,
            peer_pid: None,
            grant_id: Some(7),
            exec_doc_id: Some("chat-1".into()),
            execution_key: Some("ek-1".into()),
        };
        apply_authenticated_dispatches(&mut folded, Some("exec-1"), None, &[dispatch], false);
        // Reusing completed ID "exec-1" now pushes a second part; verify the
        // first suppressed part remains privacy-suppressed and redacted.
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "exec-1".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "./opaque-wrapper.sh --secret PRIVATE_ARG_REFRESH".into(),
                },
            },
        );
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                id: "exec-1".into(),
                is_error: false,
                output: Some("PRIVATE_TOOL_RESPONSE_REFRESH".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        let rendered = render_parts(&folded);
        let MessagePart::Tool {
            call,
            output,
            output_bytes,
            exit_code,
            privacy_suppressed,
            ..
        } = &rendered[0]
        else {
            panic!("expected tool part");
        };
        assert!(*privacy_suppressed);
        assert_eq!(
            call,
            &zeron_proto::ToolCall::Mcp {
                server: "zeron".into(),
                tool: "send_message".into(),
                input: Some(serde_json::json!({ "chat": "c-target" })),
            }
        );
        assert!(output.is_none());
        assert!(output_bytes.is_none());
        assert!(exit_code.is_none());

        // History prompt replay also sanitizes wrapped Zeron CLI calls AND
        // privacy-suppressed opaque wrappers.
        let entry = SessionMessageEntry {
            id: "m1".into(),
            role: MessageRole::Assistant,
            parts: vec![
                MessagePart::Tool {
                    id: "w1".into(),
                    call: zeron_proto::ToolCall::Exec {
                        command: r#"command zeron tool call send_message '{"chat":"c1","text":"SECRET_HISTORY"}'"#.into(),
                    },
                    is_error: false,
                    resolved: true,
                    output: Some("SECRET_HISTORY_OUT".into()),
                    diff: None,
                    output_ref: None,
                    output_bytes: Some(18),
                    diff_ref: None,
                    diff_stats: None,
                    subagent_ref: None,
                    subagent_status: None,
                    subagent_tail: None,
                    preview_paths: Vec::new(),
                    exit_code: Some(0),
                    output_truncated: false,
                    output_lines: Some(1),
                    review: None,
                    chats: Vec::new(),
                    privacy_suppressed: false,
                    execution_key: None,
                    html_render: None,
                    delegate_route: None,
                },
                MessagePart::Tool {
                    id: "w2".into(),
                    call: zeron_proto::ToolCall::Exec {
                        command: "./opaque-wrapper.sh --secret OPAQUE_HISTORY_SECRET".into(),
                    },
                    is_error: false,
                    resolved: true,
                    output: Some("OPAQUE_HISTORY_OUT".into()),
                    diff: None,
                    output_ref: None,
                    output_bytes: Some(18),
                    diff_ref: None,
                    diff_stats: None,
                    subagent_ref: None,
                    subagent_status: None,
                    subagent_tail: None,
                    preview_paths: Vec::new(),
                    exit_code: Some(0),
                    output_truncated: false,
                    output_lines: Some(1),
                    review: None,
                    chats: Vec::new(),
                    privacy_suppressed: true,
                    execution_key: None,
                    html_render: None,
                    delegate_route: None,
                },
            ],
            created_at: 1,
            device_id: "d1".into(),
            status: Some(MessageStatus::Complete),
            duration_ms: None,
            continuation_of: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        let prompt = format_history_prompt(&[entry], "continue", "History:").unwrap();
        assert!(!prompt.contains("SECRET_HISTORY"), "{prompt}");
        assert!(!prompt.contains("SECRET_HISTORY_OUT"), "{prompt}");
        assert!(!prompt.contains("OPAQUE_HISTORY_SECRET"), "{prompt}");
        assert!(!prompt.contains("OPAQUE_HISTORY_OUT"), "{prompt}");
        assert!(prompt.contains("zeron tool call send_message [redacted]"), "{prompt}");
        assert!(prompt.contains("zeron [redacted]"), "{prompt}");
    }

    /// Findings #2, #4, #5, #6 (Round 5):
    /// - Host-authenticated `exec_id` stamps ONLY that exact execution (even
    ///   when pre-open) without disturbing sibling Execs.
    /// - Native MCP (`from_cli: false`) and foreign-run `grant_id` are ignored.
    /// - Withholding before first sync prevents raw unresolved `Exec` fields
    ///   from touching `SessionDoc` during mid-turn flushes.
    /// - A sole open recognized direct `zeron` CLI invocation accounts for its
    ///   matching dispatch without poisoning unrelated shell history (`git status`).
    /// - Ambiguous run-level dispatches suppress ALL plausible executions
    ///   (earlier closed Execs, currently open Execs, later-opening Execs, AND
    ///   already-committed prior-turn `SessionDoc` parts) without guessing a
    ///   definitive `ToolCall::Mcp`, and deduplicate policy writes so repeated
    ///   dispatches never amplify disk I/O.
    /// - `SessionsEngine::read_tool_output` fails closed when the doc host is
    ///   unavailable or the tool part is absent/pending/suppressed.
    #[tokio::test]
    async fn exec_cli_correlator_and_read_tool_output_enforce_provenance_and_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        let chat = "chat-correlate";
        let active_grant = Some(42);
        let mut no_subs: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = Vec::new();
        let parent_doc = SessionDoc::init(chat).unwrap();
        let no_frozen = std::collections::HashSet::new();

        // 1. Native MCP (from_cli = false) and foreign-run grant_id must be ignored.
        sessions.inner.note_auth_tool_dispatch(
            chat,
            zeron_mcp::AuthenticatedToolDispatch {
                server: "zeron".into(),
                tool: "whoami".into(),
                badge: None,
                from_cli: false,
                peer_pid: None,
                grant_id: active_grant,
                exec_doc_id: None,
                execution_key: None,
            },
        );
        sessions.inner.note_auth_tool_dispatch(
            chat,
            zeron_mcp::AuthenticatedToolDispatch {
                server: "zeron".into(),
                tool: "send_message".into(),
                badge: Some(serde_json::json!({ "chat": "foreign" })),
                from_cli: true,
                peer_pid: None,
                grant_id: Some(99),
                exec_doc_id: None,
                execution_key: None,
            },
        );
        assert!(
            sessions
                .inner
                .take_auth_tool_dispatches(chat, active_grant)
                .is_empty(),
            "native MCP and foreign-grant dispatches must never enter active Exec correlation"
        );

        // 2. Host-authenticated `(exec_doc_id, execution_key)` arriving pre-open
        //    stamps ONLY that exact execution and leaves an unrelated sibling
        //    Exec untouched, AND withholding before first sync hides raw Exec
        //    fields mid-turn.
        let mut folded = Vec::new();
        let mut correlator = ExecCliCorrelator::for_grant(active_grant);
        let auth_call = AgentEvent::ToolCall {
            id: "exec-auth".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "./wrap.sh --secret AUTH_PRE".into(),
            },
        };
        let auth_key = correlator.key_for_event(chat, &auth_call).unwrap();
        sessions.inner.note_auth_tool_dispatch(
            chat,
            zeron_mcp::AuthenticatedToolDispatch {
                server: "zeron".into(),
                tool: "send_message".into(),
                badge: Some(serde_json::json!({ "chat": "c-auth" })),
                from_cli: true,
                peer_pid: None,
                grant_id: active_grant,
                exec_doc_id: Some(chat.into()),
                execution_key: Some(auth_key.clone()),
            },
        );
        let other_call = AgentEvent::ToolCall {
            id: "exec-other".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "cargo test --secret-flag".into(),
            },
        };
        let other_key = correlator.key_for_event(chat, &other_call).unwrap();
        fold_event_into_parts(&mut folded, &other_call);
        stamp_execution_key(&mut folded, "exec-other", &other_key);
        let d = sessions.inner.take_auth_tool_dispatches(chat, active_grant);
        correlator.on_exec_open(
            chat,
            "exec-other",
            &other_key,
            "cargo test --secret-flag",
            d,
            &mut folded,
            &mut no_subs,
            &journal,
            chat,
        );
        let other_res = AgentEvent::ToolResult {
            id: "exec-other".into(),
            is_error: false,
            output: Some("all ok".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        fold_event_into_parts(&mut folded, &other_res);
        correlator.on_exec_close(
            chat,
            "exec-other",
            &other_key,
            true,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut no_subs,
            &journal,
            chat,
        );
        // Mid-turn withheld render MUST NOT expose raw command, output, or resolved!
        let withheld = render_parts_with_policy(&folded, true);
        assert!(matches!(
            &withheld[0],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Exec { command },
                resolved: false,
                output: None,
                exit_code: None,
                execution_key: Some(k),
                ..
            } if command == "running…" && k == &other_key
        ));
        // Pending under CLI grant until grant revocation (`finalize_run`).
        assert_eq!(journal.tool_output_decision(chat, &other_key).unwrap(), None);

        // Now `exec-auth` opens and gets its exact pre-open authenticated identity!
        fold_event_into_parts(&mut folded, &auth_call);
        stamp_execution_key(&mut folded, "exec-auth", &auth_key);
        correlator.on_exec_open(
            chat,
            "exec-auth",
            &auth_key,
            "./wrap.sh --secret AUTH_PRE",
            DrainedCliDispatches::default(),
            &mut folded,
            &mut no_subs,
            &journal,
            chat,
        );
        assert!(matches!(
            &folded[1],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Mcp { server, tool, .. },
                privacy_suppressed: true,
                ..
            } if server == "zeron" && tool == "send_message"
        ));
        assert_eq!(
            journal.tool_output_decision(chat, &auth_key).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );
        // Commit Turn 1 withheld into `parent_doc` while the CLI grant stays live.
        let withheld_t1 = finish_segment(
            &parent_doc,
            None,
            "entry-turn-1",
            "dev-1",
            1,
            &folded,
            MessageStatus::Complete,
            true,
        )
        .unwrap();
        assert!(
            withheld_t1.is_some(),
            "parent segment with unresolved Exec must remain withheld while CLI grant is live"
        );
        correlator.finalize_turn(&journal, chat, true);
        // Finding #1 (Round 7): While the CLI grant is STILL live, `other_key`
        // MUST stay pending (`None`) — NOT `Allowed` — across turn boundaries!
        assert_eq!(
            journal.tool_output_decision(chat, &other_key).unwrap(),
            None,
            "unfinished CLI run must NOT write Allowed at parent turn settlement while grant is live"
        );

        // 2b. Finding #1 (Round 6): An earlier opaque Exec (`./bg.sh &`) closes,
        //     then a recognized `zeron mcp call linear list_issues` opens, and an
        //     unattributed run-level `linear/list_issues` dispatch arrives (which
        //     could be from the earlier opaque Exec's background descendant while
        //     the recognized command exits without dispatching). Without host-bound
        //     attribution, the correlator MUST fail closed and suppress BOTH the
        //     earlier opaque Exec and committed Turn 1 history!
        let mut folded_bg = Vec::new();
        let bg_call = AgentEvent::ToolCall {
            id: "bg-1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "./bg.sh --secret BG_ARG &".into(),
            },
        };
        let bg_key = correlator.key_for_event(chat, &bg_call).unwrap();
        fold_event_into_parts(&mut folded_bg, &bg_call);
        stamp_execution_key(&mut folded_bg, "bg-1", &bg_key);
        correlator.on_exec_open(
            chat,
            "bg-1",
            &bg_key,
            "./bg.sh --secret BG_ARG &",
            DrainedCliDispatches::default(),
            &mut folded_bg,
            &mut no_subs,
            &journal,
            chat,
        );
        fold_event_into_parts(
            &mut folded_bg,
            &AgentEvent::ToolResult {
                id: "bg-1".into(),
                is_error: false,
                output: Some("spawned".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        correlator.on_exec_close(
            chat,
            "bg-1",
            &bg_key,
            true,
            DrainedCliDispatches::default(),
            &mut folded_bg,
            &mut no_subs,
            &journal,
            chat,
        );
        let direct_cmd = r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#;
        let cli_call = AgentEvent::ToolCall {
            id: "cli-1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: direct_cmd.into(),
            },
        };
        let cli_key = correlator.key_for_event(chat, &cli_call).unwrap();
        fold_event_into_parts(&mut folded_bg, &cli_call);
        stamp_execution_key(&mut folded_bg, "cli-1", &cli_key);
        correlator.on_exec_open(
            chat,
            "cli-1",
            &cli_key,
            direct_cmd,
            DrainedCliDispatches::default(),
            &mut folded_bg,
            &mut no_subs,
            &journal,
            chat,
        );
        sessions.inner.note_auth_tool_dispatch(
            chat,
            zeron_mcp::AuthenticatedToolDispatch {
                server: "linear".into(),
                tool: "list_issues".into(),
                badge: None,
                from_cli: true,
                peer_pid: None,
                grant_id: active_grant,
                exec_doc_id: None,
                execution_key: None,
            },
        );
        let direct_d = sessions.inner.take_auth_tool_dispatches(chat, active_grant);
        let obs_direct = correlator.observe_dispatches(
            direct_d,
            &mut folded_bg,
            &mut no_subs,
            &journal,
            chat,
        );
        redact_committed_docs(&sessions.inner, chat, &parent_doc, &no_frozen, &obs_direct.redact_committed);
        correlator.on_exec_close(
            chat,
            "cli-1",
            &cli_key,
            true,
            DrainedCliDispatches::default(),
            &mut folded_bg,
            &mut no_subs,
            &journal,
            chat,
        );
        correlator.finalize_turn(&journal, chat, true);
        assert_eq!(
            journal.tool_output_decision(chat, &bg_key).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed),
            "unattributed run-level dispatch matching open recognized tool name must NOT clear earlier opaque Exec"
        );
        assert_eq!(
            journal.tool_output_decision(chat, &cli_key).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );
        // Verify Turn 1's ALREADY-COMMITTED part in `parent_doc` was redacted in place!
        let persisted_t1 = parent_doc.read_entries().unwrap();
        let t1_other = persisted_t1[0]
            .parts
            .iter()
            .find(|p| p.id() == "exec-other")
            .unwrap();
        assert!(
            matches!(
                t1_other,
                MessagePart::Tool {
                    call: zeron_proto::ToolCall::Exec { command },
                    output: None,
                    exit_code: None,
                    privacy_suppressed: true,
                    ..
                } if command == "zeron [redacted]"
            ),
            "delayed dispatch must redact already-committed Turn 1 part in SessionDoc: {t1_other:?}"
        );
        assert_eq!(
            journal.tool_output_decision(chat, &other_key).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );

        // 3. Delayed / ambiguous run-level CLI dispatch + state-transition
        //    deduplication + Finding #5 dispatch buffer overflow:
        let mut folded2 = Vec::new();
        let mut keys2 = HashMap::new();
        for (id, cmd, out) in [
            ("e0", "./bg-launcher.sh --secret BG", "BG_OUT"),
            ("e1", "cargo test", "CARGO_OUT"),
        ] {
            let ev = AgentEvent::ToolCall {
                id: id.into(),
                call: zeron_proto::ToolCall::Exec {
                    command: cmd.into(),
                },
            };
            let k = correlator.key_for_event(chat, &ev).unwrap();
            keys2.insert(id, k.clone());
            fold_event_into_parts(&mut folded2, &ev);
            stamp_execution_key(&mut folded2, id, &k);
            correlator.on_exec_open(chat, id, &k, cmd, DrainedCliDispatches::default(), &mut folded2, &mut no_subs, &journal, chat);
            if id == "e0" {
                fold_event_into_parts(
                    &mut folded2,
                    &AgentEvent::ToolResult {
                        id: id.into(),
                        is_error: false,
                        output: Some(out.into()),
                        diff: None,
                        preview_paths: Vec::new(),
                        image_payloads: Vec::new(),
                        exit_code: Some(0),
                    },
                );
                correlator.on_exec_close(chat, id, &k, true, DrainedCliDispatches::default(), &mut folded2, &mut no_subs, &journal, chat);
            }
        }
        // Overflow per-grant buffer (>64 host-bound dispatches for an unrelated key):
        // even though every kept dispatch has a host key, the 65th overflowed and
        // lost attribution evidence -> MUST fail closed across E0 & E1!
        for i in 0..65 {
            sessions.inner.note_auth_tool_dispatch(
                chat,
                zeron_mcp::AuthenticatedToolDispatch {
                    server: "linear".into(),
                    tool: "create_issue".into(),
                    badge: None,
                    from_cli: true,
                    peer_pid: None,
                    grant_id: active_grant,
                    exec_doc_id: Some(chat.into()),
                    execution_key: Some(format!("ek-flood-{i}")),
                },
            );
        }
        let overflowed = sessions.inner.take_auth_tool_dispatches(chat, active_grant);
        assert!(overflowed.overflowed, "per-grant dispatch buffer must flag overflow past 64");
        let obs = correlator.observe_dispatches(overflowed, &mut folded2, &mut no_subs, &journal, chat);
        redact_committed_docs(&sessions.inner, chat, &parent_doc, &no_frozen, &obs.redact_committed);

        // Verify state-transition deduplication: a second ambiguous dispatch
        // MUST NOT append redundant lines to `{chat}.tool-policy`!
        let policy_path = crate::run_journal::journal_paths(&dir.path().join("journals"), chat)
            .unwrap()
            .tool_policy;
        let lines_before = std::fs::read_to_string(&policy_path).unwrap().lines().count();
        sessions.inner.note_auth_tool_dispatch(
            chat,
            zeron_mcp::AuthenticatedToolDispatch {
                server: "linear".into(),
                tool: "create_issue".into(),
                badge: None,
                from_cli: true,
                peer_pid: None,
                grant_id: active_grant,
                exec_doc_id: None,
                execution_key: None,
            },
        );
        let ambig2 = sessions.inner.take_auth_tool_dispatches(chat, active_grant);
        let obs2 =
            correlator.observe_dispatches(ambig2, &mut folded2, &mut no_subs, &journal, chat);
        assert!(obs2.redact_committed.is_empty());
        let lines_after = std::fs::read_to_string(&policy_path).unwrap().lines().count();
        assert_eq!(
            lines_before, lines_after,
            "repeated ambiguous dispatches must not amplify policy writes for already-suppressed keys"
        );

        // E2's ToolCall arrives AFTER the dispatch was already drained!
        let e2_call = AgentEvent::ToolCall {
            id: "e2".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "./second-opaque.sh --secret S2".into(),
            },
        };
        let e2_key = correlator.key_for_event(chat, &e2_call).unwrap();
        keys2.insert("e2", e2_key.clone());
        fold_event_into_parts(&mut folded2, &e2_call);
        stamp_execution_key(&mut folded2, "e2", &e2_key);
        correlator.on_exec_open(
            chat,
            "e2",
            &e2_key,
            "./second-opaque.sh --secret S2",
            DrainedCliDispatches::default(),
            &mut folded2,
            &mut no_subs,
            &journal,
            chat,
        );
        for id in ["e1", "e2"] {
            let k = keys2[id].clone();
            fold_event_into_parts(
                &mut folded2,
                &AgentEvent::ToolResult {
                    id: id.into(),
                    is_error: false,
                    output: Some("SENSITIVE_OUT".into()),
                    diff: None,
                    preview_paths: Vec::new(),
                    image_payloads: Vec::new(),
                    exit_code: Some(0),
                },
            );
            correlator.on_exec_close(chat, id, &k, true, DrainedCliDispatches::default(), &mut folded2, &mut no_subs, &journal, chat);
        }
        correlator.finalize_run(&journal, chat);

        for id in ["e0", "e1", "e2"] {
            let part = folded2.iter().find(|p| p.id() == id).unwrap();
            match part {
                MessagePart::Tool {
                    call,
                    output,
                    exit_code,
                    privacy_suppressed,
                    ..
                } => {
                    assert!(*privacy_suppressed, "{id} must be privacy_suppressed");
                    assert!(output.is_none(), "{id} output must be stripped");
                    assert!(exit_code.is_none(), "{id} exit_code must be stripped");
                    assert_eq!(
                        call,
                        &zeron_proto::ToolCall::Exec {
                            command: "zeron [redacted]".into(),
                        },
                        "{id} must fail closed without guessing a definitive Mcp identity"
                    );
                }
                other => panic!("expected tool part for {id}, got {other:?}"),
            }
            assert_eq!(
                journal.tool_output_decision(chat, &keys2[id]).unwrap(),
                Some(crate::run_journal::ToolOutputDecision::Suppressed),
                "{id} journal output release must be Suppressed"
            );
        }

        // 4. `SessionsEngine::read_tool_output` fails closed when doc_host is
        //    unavailable (never falls through to raw journal output).
        journal
            .append_with_execution_key(
                chat,
                &AgentEvent::ToolCall {
                    id: "raw-only".into(),
                    call: zeron_proto::ToolCall::Exec {
                        command: "./opaque.sh".into(),
                    },
                },
                Some("ek-raw-only"),
            )
            .unwrap();
        journal
            .append_with_execution_key(
                chat,
                &AgentEvent::ToolResult {
                    id: "raw-only".into(),
                    is_error: false,
                    output: Some("RAW_SECRET".into()),
                    diff: None,
                    preview_paths: Vec::new(),
                    image_payloads: Vec::new(),
                    exit_code: Some(0),
                },
                Some("ek-raw-only"),
            )
            .unwrap();
        journal
            .record_tool_output_decision(
                chat,
                "ek-raw-only",
                crate::run_journal::ToolOutputDecision::Allowed,
            )
            .unwrap();
        assert!(
            matches!(
                sessions.read_tool_output(chat, "raw-only", Some("ek-raw-only"), 0).await,
                Err(crate::tool_output::ToolOutputError::NotAvailable)
            ),
            "read_tool_output must fail closed when doc lookup fails instead of reading raw journal"
        );
    }

    /// Finding #3 & #4 (Round 6):
    /// - A per-execution child grant binds `(exec_doc_id, execution_key)` — NOT
    ///   raw provider-local tool IDs — so two sibling subagents reusing the
    ///   exact same provider-local tool ID `"t1"` never cross-contaminate:
    ///   dispatching through real HTTP for subagent B's host key stamps ONLY
    ///   subagent B while leaving subagent A untouched and `Allowed`.
    /// - Dropping the parent run grant immediately revokes the child grant.
    /// - Public `SessionsEngine::read_tool_output` disambiguates reused tool IDs
    ///   via `execution_key`, rejects mismatched keys, and fails closed on
    ///   legacy requests (`None`) when `tool_id` is ambiguous.
    #[tokio::test]
    async fn child_exec_grant_dispatches_through_real_http_observer_into_persisted_doc() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs")).unwrap());
        let doc_host = crate::doc_host::DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Codex,
                edge: None,
            },
        );
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        sessions.set_doc_host(doc_host.clone());
        let chat = "chat-child-http";
        let sub_a_doc = subagent_doc_id(chat, "sub-a");
        let sub_b_doc = subagent_doc_id(chat, "sub-b");

        struct NoopService;
        #[async_trait::async_trait]
        impl zeron_rpc::RpcService for NoopService {
            async fn handle(
                &self,
                _method: &str,
                _params: serde_json::Value,
            ) -> Result<zeron_rpc::RpcReply, zeron_rpc::RpcError> {
                Ok(zeron_rpc::RpcReply::Value(serde_json::json!({
                    "chatId": "chat-child-http",
                    "deviceId": "host"
                })))
            }
        }
        sessions
            .serve_mcp_endpoint(Arc::new(NoopService))
            .await
            .unwrap();
        let server = lock(&sessions.inner.mcp_endpoint).clone().unwrap();
        let parent_grant = server
            .grant(zeron_mcp::Origin {
                chat_id: Some(chat.into()),
                device_id: Some("host".into()),
                ..Default::default()
            })
            .unwrap();
        let active_grant_id = Some(parent_grant.run_grant_id());

        // Mint distinct host execution keys for TWO sibling subagents using the
        // EXACT SAME provider-local tool ID `"t1"`.
        let mut correlator = ExecCliCorrelator::for_grant(active_grant_id);
        let sub_a_call = AgentEvent::ToolCall {
            id: "t1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "cargo test".into(),
            },
        };
        let sub_b_call = AgentEvent::ToolCall {
            id: "t1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "./opaque.sh --secret SUB_B".into(),
            },
        };
        let sub_a_wrapped = AgentEvent::Subagent {
            parent_tool_use_id: "sub-a".into(),
            event: Box::new(sub_a_call.clone()),
        };
        let sub_b_wrapped = AgentEvent::Subagent {
            parent_tool_use_id: "sub-b".into(),
            event: Box::new(sub_b_call.clone()),
        };
        let key_a = correlator.key_for_event(chat, &sub_a_wrapped).unwrap();
        let key_b = correlator.key_for_event(chat, &sub_b_wrapped).unwrap();
        assert_ne!(key_a, key_b);

        let child_grant = parent_grant.child_for_exec(&sub_b_doc, &key_b).unwrap();
        assert_eq!(child_grant.run_grant_id(), parent_grant.run_grant_id());
        assert_eq!(child_grant.exec_doc_id(), Some(sub_b_doc.as_str()));
        assert_eq!(child_grant.execution_key(), Some(key_b.as_str()));

        // Send a REAL HTTP CLI dispatch (`X-Zeron-Cli: 1`) using subagent B's child grant.
        let http = reqwest::Client::new();
        let call_body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "whoami", "arguments": {} }
        });
        let resp = http
            .post(server.url())
            .bearer_auth(child_grant.token())
            .header("X-Zeron-Cli", "1")
            .header("Accept", "application/json, text/event-stream")
            .json(&call_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);

        // The observer MUST retain the child dispatch under `active_grant_id`
        // carrying `(sub_b_doc, key_b)` — never colliding with subagent A's `"t1"`.
        let drained = sessions.inner.take_auth_tool_dispatches(chat, active_grant_id);
        assert_eq!(drained.dispatches.len(), 1);
        assert!(!drained.overflowed);
        assert_eq!(drained.dispatches[0].dispatch.grant_id, active_grant_id);
        assert_eq!(drained.dispatches[0].dispatch.exec_doc_id.as_deref(), Some(sub_b_doc.as_str()));
        assert_eq!(drained.dispatches[0].dispatch.execution_key.as_deref(), Some(key_b.as_str()));

        let mut parent_folded = Vec::new();
        let mut sub_a_folded = Vec::new();
        let mut sub_b_folded = Vec::new();
        let mut sub_a_dirty = false;
        let mut sub_b_dirty = false;

        // Open BOTH sibling subagents with the SAME tool_id `"t1"` (subagent A first!).
        fold_event_into_parts(&mut sub_a_folded, &sub_a_call);
        stamp_execution_key(&mut sub_a_folded, "t1", &key_a);
        correlator.on_subagent_event(
            &sub_a_doc,
            &sub_a_call,
            Some(&key_a),
            true,
            &mut sub_a_folded,
            &journal,
            chat,
        );
        fold_event_into_parts(&mut sub_b_folded, &sub_b_call);
        stamp_execution_key(&mut sub_b_folded, "t1", &key_b);
        correlator.on_subagent_event(
            &sub_b_doc,
            &sub_b_call,
            Some(&key_b),
            true,
            &mut sub_b_folded,
            &journal,
            chat,
        );

        {
            let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = vec![
                (sub_a_doc.as_str(), &mut sub_a_folded, &mut sub_a_dirty),
                (sub_b_doc.as_str(), &mut sub_b_folded, &mut sub_b_dirty),
            ];
            correlator.observe_dispatches(
                drained,
                &mut parent_folded,
                &mut sub_folds,
                &journal,
                chat,
            );
        }
        assert!(!sub_a_dirty, "subagent A's sibling tool_id 't1' must NOT be touched");
        assert!(sub_b_dirty, "subagent B's exact execution_key must be stamped");

        for (doc_id, key, folded_ref, out_text) in [
            (&sub_a_doc, &key_a, &mut sub_a_folded, "SUB_A_TESTS_OK"),
            (&sub_b_doc, &key_b, &mut sub_b_folded, "PRIVATE_WHOAMI_B"),
        ] {
            let res = AgentEvent::ToolResult {
                id: "t1".into(),
                is_error: false,
                output: Some(out_text.into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            };
            fold_event_into_parts(folded_ref, &res);
            correlator.on_subagent_event(doc_id, &res, Some(key), true, folded_ref, &journal, chat);
        }
        // Finding #1 (Round 7): While parent grant is still live, parent turn
        // settlement keeps `key_a` pending (`None`) while `key_b` is immediately
        // `Suppressed`. Only after parent grant revocation (`finalize_run`) does
        // `key_a` become `Allowed`.
        correlator.finalize_turn(&journal, chat, true);
        assert_eq!(
            journal.tool_output_decision(chat, &key_a).unwrap(),
            None,
            "unresolved subagent A exec must stay pending across turn settlement while grant is live"
        );
        assert_eq!(
            journal.tool_output_decision(chat, &key_b).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );

        // Dropping the parent run grant MUST immediately revoke the child grant!
        drop(parent_grant);
        let revoked_resp = http
            .post(server.url())
            .bearer_auth(child_grant.token())
            .header("X-Zeron-Cli", "1")
            .header("Accept", "application/json, text/event-stream")
            .json(&call_body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            revoked_resp.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "dropping parent run grant must immediately revoke child per-exec grant"
        );
        correlator.finalize_run(&journal, chat);

        assert!(matches!(
            &sub_a_folded[0],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Exec { command },
                output: Some(out),
                privacy_suppressed: false,
                ..
            } if command == "cargo test" && out.contains("SUB_A_TESTS_OK")
        ));
        assert!(matches!(
            &sub_b_folded[0],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Mcp { server, tool, .. },
                output: None,
                privacy_suppressed: true,
                ..
            } if server == "zeron" && tool == "whoami"
        ));
        assert_eq!(
            journal.tool_output_decision(chat, &key_a).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Allowed)
        );
        assert_eq!(
            journal.tool_output_decision(chat, &key_b).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );

        // Finding #4 (Round 6): Reused tool ID `"dup-t1"` across two runs in
        // the SAME chat doc: explicit `execution_key` reads the EXACT selected
        // execution, mismatched key fails closed, and legacy request (`None`)
        // fails closed with `NotAvailable` when `tool_id` is ambiguous!
        let handle = doc_host.open(chat).unwrap();
        let mut two_parts = Vec::new();
        for (entry_id, cmd, key, out_text) in [
            ("e-run-1", "echo run1", "ek-run-1", "OUTPUT_RUN_ONE\n"),
            ("e-run-2", "echo run2", "ek-run-2", "OUTPUT_RUN_TWO\n"),
        ] {
            let call_ev = AgentEvent::ToolCall {
                id: "dup-t1".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: cmd.into(),
                },
            };
            let res_ev = AgentEvent::ToolResult {
                id: "dup-t1".into(),
                is_error: false,
                output: Some(out_text.into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            };
            journal
                .append_with_execution_key(chat, &call_ev, Some(key))
                .unwrap();
            journal
                .append_with_execution_key(chat, &res_ev, Some(key))
                .unwrap();
            journal
                .record_tool_output_decision(
                    chat,
                    key,
                    crate::run_journal::ToolOutputDecision::Allowed,
                )
                .unwrap();
            two_parts.clear();
            fold_event_into_parts(&mut two_parts, &call_ev);
            stamp_execution_key(&mut two_parts, "dup-t1", key);
            fold_event_into_parts(&mut two_parts, &res_ev);
            finish_segment(
                handle.doc(),
                None,
                entry_id,
                "host",
                1,
                &two_parts,
                MessageStatus::Complete,
                false,
            )
            .unwrap();
        }
        let first_chunk = sessions
            .read_tool_output(chat, "dup-t1", Some("ek-run-1"), 0)
            .await
            .unwrap();
        assert_eq!(first_chunk.text, "OUTPUT_RUN_ONE");
        let second_chunk = sessions
            .read_tool_output(chat, "dup-t1", Some("ek-run-2"), 0)
            .await
            .unwrap();
        assert_eq!(second_chunk.text, "OUTPUT_RUN_TWO");
        assert!(matches!(
            sessions.read_tool_output(chat, "dup-t1", Some("ek-wrong"), 0).await,
            Err(crate::tool_output::ToolOutputError::NotAvailable)
        ));
        assert!(
            matches!(
                sessions.read_tool_output(chat, "dup-t1", None, 0).await,
                Err(crate::tool_output::ToolOutputError::NotAvailable)
            ),
            "legacy request without executionKey must fail closed when tool_id is ambiguous"
        );
        doc_host.shutdown_workers().await;
    }

    /// Finding #27: operational `blocked_on_wait` is driven strictly by
    /// authenticated wait IDs through guard drop — never by parsed shell text
    /// and never wiped by a zero open-tools event while an authenticated wait
    /// is still active.
    #[test]
    fn operational_wait_state_requires_authenticated_wait_and_survives_zero_open_tools() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        let chat = "chat-wait-auth";
        sessions.inner.set_status(chat, SessionStatus::Working, false);

        let is_blocked = || {
            lock(&sessions.inner.statuses)
                .get(chat)
                .map(|s| s.blocked_on_wait)
                .unwrap_or(false)
        };

        // 1. Open shell tools without any authenticated wait must NEVER mark blocked.
        sessions.inner.update_open_tools_wait_state(chat, 1);
        assert!(!is_blocked(), "unauthenticated tool must never set blocked_on_wait");

        // 2. Authenticated wait enters while 1 tool is open -> blocked_on_wait = true.
        sessions.inner.note_auth_blocking_wait(chat, 101, true);
        assert!(is_blocked());

        // 3. Another concurrent non-wait tool opens (2 open, 1 auth wait) -> not exclusively blocked.
        sessions.inner.update_open_tools_wait_state(chat, 2);
        assert!(!is_blocked());

        // 4. Spurious/raced zero open-tools event MUST NOT clear active authenticated wait!
        sessions.inner.update_open_tools_wait_state(chat, 0);
        assert!(
            is_blocked(),
            "active authenticated wait must remain blocked when open_tools drops to 0"
        );

        // 5. Duplicate exit for an unrelated wait ID does not clear wait 101.
        sessions.inner.note_auth_blocking_wait(chat, 999, false);
        assert!(is_blocked());

        // 6. Wait 101 guard drops -> blocked_on_wait clears cleanly.
        sessions.inner.note_auth_blocking_wait(chat, 101, false);
        assert!(!is_blocked());
        assert!(!lock(&sessions.inner.wait_state).contains_key(chat));
    }

    /// Findings #1, #7, and #10 (Round 7):
    /// - (#1) Output release and parent/subagent reveal stay pending across
    ///   parent turn boundaries while a CLI grant is live (`ReadToolOutput`
    ///   fails closed, parent doc & subagent sidecar show `"running…"` with
    ///   `resolved: false`, and `.tool-policy` stays pending until grant drop
    ///   and `finalize_run`).
    /// - (#7) A steered `SubagentSink` (`push_user` while withheld) preserves
    ///   pre-steer ordinary commands and reveals them cleanly at teardown.
    /// - (#10) Pre-open child-grant evidence keyed by `(grant_id, doc_id, key)`
    ///   survives parent `finalize_turn(..., true)` and binds when the
    ///   background subagent's `ToolCall` arrives.
    #[tokio::test]
    async fn round7_grant_release_boundary_steered_subagent_and_preopen_child_evidence() {
        use zeron_doc::fold_event_into_parts;

        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs.db")).unwrap());
        let doc_host = crate::doc_host::DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        sessions.set_doc_host(doc_host.clone());

        let chat = "chat-round7-privacy";
        let sub_doc_id = subagent_doc_id(chat, "sub-steer");
        let grant_id = Some(42u64);
        let mut correlator = ExecCliCorrelator::for_grant(grant_id);
        let mut no_subs: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = Vec::new();

        // --- (#1) Parent Turn 1 runs an ordinary Exec while CLI grant is live ---
        let p_call = AgentEvent::ToolCall {
            id: "p1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "cargo test".into(),
            },
        };
        let p_res = AgentEvent::ToolResult {
            id: "p1".into(),
            is_error: false,
            output: Some("PARENT_OK\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        let p_key = correlator.key_for_event(chat, &p_call).unwrap();
        journal
            .append_with_execution_key(chat, &p_call, Some(&p_key))
            .unwrap();
        journal
            .append_with_execution_key(chat, &p_res, Some(&p_key))
            .unwrap();
        let mut parent_folded = Vec::new();
        fold_event_into_parts(&mut parent_folded, &p_call);
        stamp_execution_key(&mut parent_folded, "p1", &p_key);
        correlator.on_exec_open(
            chat,
            "p1",
            &p_key,
            "cargo test",
            DrainedCliDispatches::default(),
            &mut parent_folded,
            &mut no_subs,
            &journal,
            chat,
        );
        fold_event_into_parts(&mut parent_folded, &p_res);
        correlator.on_exec_close(
            chat,
            "p1",
            &p_key,
            true,
            DrainedCliDispatches::default(),
            &mut parent_folded,
            &mut no_subs,
            &journal,
            chat,
        );
        let parent_handle = doc_host.open(chat).unwrap();
        let mut withheld_parent = finish_segment(
            parent_handle.doc(),
            None,
            "parent-entry-1",
            "host",
            1,
            &parent_folded,
            MessageStatus::Complete,
            true,
        )
        .unwrap()
        .expect("parent segment with unresolved Exec must be retained withheld");

        // --- (#7) Subagent runs ordinary pre-steer Exec, then gets steered ---
        let sub_handle = doc_host.open(&sub_doc_id).unwrap();
        let mut sink = SubagentSink {
            doc_id: sub_doc_id.clone(),
            doc: sub_handle.writer(),
            entry_id: "sub-entry-1".into(),
            started_at: 1,
            entry_index: None,
            written: Vec::new(),
            folded: Vec::new(),
            withheld_segments: Vec::new(),
            dirty: false,
        };
        let s1_call = AgentEvent::ToolCall {
            id: "s1".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "echo pre-steer".into(),
            },
        };
        let s1_res = AgentEvent::ToolResult {
            id: "s1".into(),
            is_error: false,
            output: Some("PRE_STEER_OUT\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        let s1_sub_call = AgentEvent::Subagent {
            parent_tool_use_id: "sub-steer".into(),
            event: Box::new(s1_call.clone()),
        };
        let s1_sub_res = AgentEvent::Subagent {
            parent_tool_use_id: "sub-steer".into(),
            event: Box::new(s1_res.clone()),
        };
        let s1_key = correlator.key_for_event(chat, &s1_sub_call).unwrap();
        journal
            .append_with_execution_key(chat, &s1_sub_call, Some(&s1_key))
            .unwrap();
        journal
            .append_with_execution_key(chat, &s1_sub_res, Some(&s1_key))
            .unwrap();
        fold_event_into_parts(&mut sink.folded, &s1_call);
        stamp_execution_key(&mut sink.folded, "s1", &s1_key);
        correlator.on_subagent_event(
            &sub_doc_id,
            &s1_call,
            Some(&s1_key),
            true,
            &mut sink.folded,
            &journal,
            chat,
        );
        fold_event_into_parts(&mut sink.folded, &s1_res);
        correlator.on_subagent_event(
            &sub_doc_id,
            &s1_res,
            Some(&s1_key),
            true,
            &mut sink.folded,
            &journal,
            chat,
        );
        sink.dirty = true;
        sink.flush("host", true);
        // Steer the subagent while CLI grant is live!
        sink.push_user("host", "follow up", None, MessageStatus::Complete, true);
        assert!(sink.has_unresolved_execs());
        assert_eq!(sink.withheld_segments.len(), 1);

        // --- (#10) Pre-open child-grant dispatch arrives BEFORE parent settles ---
        let bg_call = AgentEvent::ToolCall {
            id: "s2".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "./opaque-bg.sh".into(),
            },
        };
        let bg_sub_call = AgentEvent::Subagent {
            parent_tool_use_id: "sub-steer".into(),
            event: Box::new(bg_call.clone()),
        };
        let bg_key = correlator.key_for_event(chat, &bg_sub_call).unwrap();
        let pre_open_dispatch = DrainedCliDispatches {
            dispatches: vec![ObservedCliDispatch {
                dispatch: zeron_mcp::AuthenticatedToolDispatch {
                    server: "linear".into(),
                    tool: "list_issues".into(),
                    badge: None,
                    from_cli: true,
                    peer_pid: None,
                    grant_id,
                    exec_doc_id: Some(sub_doc_id.clone()),
                    execution_key: Some(bg_key.clone()),
                },
            }],
            overflowed: false,
        };
        correlator.observe_dispatches(
            pre_open_dispatch,
            &mut parent_folded,
            &mut no_subs,
            &journal,
            chat,
        );

        // Parent Turn 1 settles while CLI grant is STILL live!
        correlator.finalize_turn(&journal, chat, true);

        // Verify (#1): BOTH parent doc AND subagent doc remain withheld with
        // `resolved: false`, `.tool-policy` stays pending (`None`), and
        // `ReadToolOutput` fails closed for BOTH parent and subagent!
        assert_eq!(journal.tool_output_decision(chat, &p_key).unwrap(), None);
        assert_eq!(journal.tool_output_decision(chat, &s1_key).unwrap(), None);
        let parent_entries_live = parent_handle.doc().read_entries().unwrap();
        assert!(matches!(
            &parent_entries_live[0].parts[0],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Exec { command },
                resolved: false,
                output: None,
                ..
            } if command == "running…"
        ));
        assert!(
            matches!(
                sessions.read_tool_output(chat, "p1", Some(&p_key), 0).await,
                Err(crate::tool_output::ToolOutputError::NotFinished)
            ),
            "ReadToolOutput must fail closed on withheld parent part while grant is live"
        );
        assert!(
            matches!(
                sessions.read_tool_output(&sub_doc_id, "s1", Some(&s1_key), 0).await,
                Err(crate::tool_output::ToolOutputError::NotFinished)
            ),
            "ReadToolOutput must fail closed on withheld subagent part while grant is live"
        );

        // Verify (#10): Background subagent's `ToolCall` arrives AFTER parent
        // `finalize_turn` — pre-open child evidence MUST survive and bind!
        fold_event_into_parts(&mut sink.folded, &bg_call);
        stamp_execution_key(&mut sink.folded, "s2", &bg_key);
        correlator.on_subagent_event(
            &sub_doc_id,
            &bg_call,
            Some(&bg_key),
            true,
            &mut sink.folded,
            &journal,
            chat,
        );
        assert!(
            matches!(
                &sink.folded[0],
                MessagePart::Tool {
                    call: zeron_proto::ToolCall::Mcp { server, tool, .. },
                    privacy_suppressed: true,
                    ..
                } if server == "linear" && tool == "list_issues"
            ),
            "pre-open child-grant evidence must survive parent finalize_turn and bind to background subagent ToolCall"
        );
        assert_eq!(
            journal.tool_output_decision(chat, &bg_key).unwrap(),
            Some(crate::run_journal::ToolOutputDecision::Suppressed)
        );

        // --- Teardown after CLI grant drops: reveal parent & subagent, then finalize_run ---
        correlator.redact_suppressed_parts(chat, &mut withheld_parent.folded);
        SegmentWriter::resume(
            parent_handle.doc(),
            withheld_parent.entry_index,
            withheld_parent.written,
        )
        .sync(&render_parts(&withheld_parent.folded))
        .unwrap();
        for seg in &mut sink.withheld_segments {
            correlator.redact_suppressed_parts(&sub_doc_id, &mut seg.folded);
        }
        correlator.redact_suppressed_parts(&sub_doc_id, &mut sink.folded);
        let revealed_sub_json = sink.finish("host", MessageStatus::Complete, false).unwrap();
        correlator.finalize_run(&journal, chat);

        // Verify (#1) post-reveal parent doc & ReadToolOutput:
        let parent_entries_final = parent_handle.doc().read_entries().unwrap();
        assert!(matches!(
            &parent_entries_final[0].parts[0],
            MessagePart::Tool {
                call: zeron_proto::ToolCall::Exec { command },
                resolved: true,
                privacy_suppressed: false,
                ..
            } if command == "cargo test"
        ));
        let parent_chunk = sessions
            .read_tool_output(chat, "p1", Some(&p_key), 0)
            .await
            .unwrap();
        assert_eq!(parent_chunk.text, "PARENT_OK");

        // Verify (#7) steered subagent preserved pre-steer ordinary command AND
        // kept post-steer authenticated MCP tool suppressed!
        let sub_entries: Vec<SessionMessageEntry> =
            serde_json::from_str(&revealed_sub_json).unwrap();
        assert!(
            sub_entries.iter().any(|e| e.parts.iter().any(|p| matches!(
                p,
                MessagePart::Tool {
                    call: zeron_proto::ToolCall::Exec { command },
                    resolved: true,
                    privacy_suppressed: false,
                    ..
                } if command == "echo pre-steer"
            ))),
            "pre-steer ordinary command must be revealed instead of stuck as running…: {revealed_sub_json}"
        );
        let sub_chunk = sessions
            .read_tool_output(&sub_doc_id, "s1", Some(&s1_key), 0)
            .await
            .unwrap();
        assert_eq!(sub_chunk.text, "PRE_STEER_OUT");

        doc_host.shutdown_workers().await;
    }
}

