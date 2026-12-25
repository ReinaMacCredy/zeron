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
    SessionMessageEntry, Written, fold_event_into_parts, sanitize_tool_call,
};
use zeron_harness::{
    CancellationToken, Harness, HarnessError, RunControls, SteerMessage, TurnControl,
};
use zeron_proto::tools::{BROWSER_TOOL, ToolGroup};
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
    Accepted,
    DeferredByUpdate,
    NotSteerable,
    WaitsForTurnEnd,
}

enum TurnStop {
    Stopped,
    Unsettled,
    NotStopped,
}

struct PendingInput {
    turn_gen: u64,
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
    pub(crate) fn signs_in(&self) -> bool {
        self.input
            .as_ref()
            .is_some_and(|input| input.questions.iter().any(|q| q.sign_in().is_some()))
    }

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
#[allow(clippy::too_many_arguments)]
fn ask_person(
    pending: &PendingInputs,
    turn_state: &Mutex<TurnState>,
    turn: &TurnControl,
    allowance: &Mutex<AccessMode>,
    grants: &Mutex<Vec<ApprovalAction>>,
    events: &mpsc::UnboundedSender<AgentEvent>,
    questions: Vec<UserInputQuestion>,
    mut tx: oneshot::Sender<Vec<UserInputAnswer>>,
) {
    let st = lock(turn_state);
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
            turn_gen: st.input_generation(turn),
            person: asks_person(&questions),
            secret: questions.iter().any(UserInputQuestion::is_secret),
            tx: answer_tx,
            questions: questions.clone(),
        },
    );
    drop(waiting);
    drop(st);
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
    questions.iter().all(|q| !q.is_computer() || q.is_consent())
}

fn release_deferred_inputs(
    deferred: &mut std::collections::VecDeque<(u64, AgentEvent)>,
    prepared: &mut std::collections::VecDeque<AgentEvent>,
    current_gen: u64,
) {
    if deferred.is_empty() {
        return;
    }
    let mut keep = std::collections::VecDeque::new();
    while let Some((entry_gen, ev)) = deferred.pop_front() {
        if entry_gen <= current_gen {
            prepared.push_back(ev);
        } else {
            keep.push_back((entry_gen, ev));
        }
    }
    *deferred = keep;
}

fn drain_pending_inputs_up_to(
    pending: &PendingInputs,
    max_gen: u64,
) -> Vec<oneshot::Sender<Vec<UserInputAnswer>>> {
    let mut map = lock(pending);
    let keys: Vec<String> = map
        .iter()
        .filter_map(|(k, entry)| (entry.turn_gen <= max_gen).then(|| k.clone()))
        .collect();
    let mut drained = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some(entry) = map.remove(&key) {
            drained.push(entry.tx);
        }
    }
    drained
}

#[derive(Debug, Clone)]
struct HarnessSessionRef {
    session_id: String,
    cwd: String,
    harness: Option<HarnessId>,
}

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

#[derive(Default)]
pub(crate) struct VoiceActivity {
    calls: std::sync::atomic::AtomicUsize,
    ended: tokio::sync::Notify,
}
impl VoiceActivity {
    pub(crate) fn live(&self) -> bool {
        self.calls.load(std::sync::atomic::Ordering::Acquire) > 0
    }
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
        self.0.ended.notify_one();
    }
}

struct TurnState {
    generation: u64,
    active: bool,
    stop_requested_gen: Option<u64>,
    redeliver_on_stop_gen: Option<u64>,
}

impl TurnState {
    fn new(idle: bool) -> Self {
        Self {
            generation: if idle { 0 } else { 1 },
            active: !idle,
            stop_requested_gen: None,
            redeliver_on_stop_gen: None,
        }
    }

    fn assign_steer_generation(&mut self, preserve_post_stop: bool) -> u64 {
        if !self.active {
            self.generation += 1;
            self.active = true;
            self.generation
        } else if preserve_post_stop && self.stop_requested_gen == Some(self.generation) {
            self.generation + 1
        } else {
            self.generation
        }
    }

    fn stop_target(&mut self, in_flight: bool) -> Option<u64> {
        if !self.active {
            if !in_flight {
                return None;
            }
            self.generation += 1;
            self.active = true;
        }
        Some(self.generation)
    }

    fn begin_turn(&mut self) -> u64 {
        if !self.active {
            self.generation += 1;
            self.active = true;
        }
        self.generation
    }

    // Prefer the harness's active turn generation when tracked so a question
    // raised immediately by a preserved post-Stop steer (G+1) before drive_run
    // processes Done(Interrupted) for G is tagged G+1 instead of G.
    fn input_generation(&self, turn: &TurnControl) -> u64 {
        let harness_gen = turn.turn_gen();
        if harness_gen > 0 && turn.generation_scoped_stop() {
            harness_gen.max(self.generation)
        } else {
            self.generation
        }
    }
}

fn signal_stop(turn: &TurnControl, generation: u64) {
    if turn.generation_scoped_stop() {
        turn.stop_turn_for(generation);
    } else {
        turn.stop_turn();
    }
}

#[derive(Default)]
struct RoutedSteerLedger {
    entries: std::collections::VecDeque<RoutedSteer>,
    closed: bool,
}

struct RunHandle {
    voice: Option<zeron_harness::codex::realtime::RealtimeHandle>,
    voice_active: Arc<VoiceActivity>,
    run_id: String,
    steerable: bool,
    runtime_config: RuntimeConfig,
    steer_tx: mpsc::Sender<SteerMessage>,
    interrupt_token: CancellationToken,
    turn: TurnControl,
    stops_turn_in_place: bool,
    steer_stops_tool: bool,
    open_tools: Arc<std::sync::atomic::AtomicUsize>,
    turn_state: Arc<Mutex<TurnState>>,
    redeliver: Arc<Mutex<Vec<RoutedSteer>>>,
    started: Arc<std::sync::atomic::AtomicBool>,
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
    routed_steers: Arc<Mutex<RoutedSteerLedger>>,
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
    credential: Option<String>,
    binary: Option<String>,
    /// Launched without the provider's own subagents (Settings → Providers):
    /// a parked session whose setting has since flipped is replaced before
    /// its next turn.
    side_chats_only: bool,
    code_mode: bool,
    zeron_mcp_only: bool,
    delegation: zeron_mcp::Delegation,
    extra_mcp_key: [u8; 32],
    tools_mode: ZeronToolsMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZeronToolsMode {
    None,
    CliOnly,
    CompactBridge,
    LegacyMcp,
}

pub(super) struct ZeronToolsSetup {
    pub(super) mode: ZeronToolsMode,
    pub(super) mcp: Option<zeron_proto::McpServer>,
    pub(super) grant: Option<zeron_mcp::http::Grant>,
    pub(super) run_file: Option<std::path::PathBuf>,
    pub(super) include_managed_external_mcp: bool,
    pub(super) system_instructions: Option<String>,
    pub(super) disable_native_subagents: bool,
}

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

fn legacy_mcp_enabled() -> bool {
    std::env::var("ZERON_LEGACY_MCP")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

fn direct_mcp_enabled() -> bool {
    std::env::var("ZERON_DIRECT_MCP")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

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
    pub sandbox: zeron_proto::SandboxLevel,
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
        idle: bool,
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
        let idle = matches!(mode, RunMode::Turn { idle: true, .. });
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
                ..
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
        #[cfg(target_os = "macos")]
        let turn = if harness_id == HarnessId::Codex {
            // Local-only profiles don't start the sync path monitor at boot.
            zeron_sync::net_path::spawn_path_monitor();
            turn.with_resume_path(zeron_sync::wake::subscribe_resume_path())
        } else {
            turn
        };
        let turn_state = Arc::new(Mutex::new(TurnState::new(idle)));
        let input_turn_state = turn_state.clone();
        let input_turn = turn.clone();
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
                    ask_person(
                        &pending,
                        &input_turn_state,
                        &input_turn,
                        &live_allowance,
                        &live_grants,
                        &events,
                        questions,
                        tx,
                    );
                    return rx;
                };
                let (pending, turn_state, turn, allowance, grants, events) = (
                    pending.clone(),
                    input_turn_state.clone(),
                    input_turn.clone(),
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
                        ask_person(
                            &pending,
                            &turn_state,
                            &turn,
                            &allowance,
                            &grants,
                            &events,
                            questions,
                            tx,
                        );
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
                turn_state,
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
                routed_steers: Arc::new(Mutex::new(RoutedSteerLedger::default())),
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
    after_stop: bool,
    request: Option<Box<RunRequest>>,
    turn_gen: u64,
}

#[derive(Debug, Clone)]
struct Revival {
    message_id: String,
    continuation: Option<String>,
}

struct Inner {
    voice: crate::voice::VoiceManager,
    device_id: String,
    runtime_tasks: Mutex<HashMap<String, Vec<zeron_proto::BackgroundTask>>>,
    command_tasks: Mutex<HashMap<String, Vec<crate::commands::CommandTask>>>,
    shutting_down: std::sync::atomic::AtomicBool,
    revive_after_shutdown: std::sync::atomic::AtomicBool,
    revivals: Mutex<HashMap<String, Revival>>,
    revivals_starting: Mutex<std::collections::HashSet<String>>,
    cancelled_sends: Mutex<HashMap<String, std::collections::HashSet<String>>>,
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
    ipc_ready: tokio::sync::Notify,
    ipc_expected: std::sync::atomic::AtomicBool,
    ipc_none: std::sync::atomic::AtomicBool,
    /// The engine's own agent MCP endpoint ([`SessionsEngine::serve_mcp_endpoint`]):
    /// runs get a token for it instead of a `zeron mcp` process.
    mcp_endpoint: Mutex<Option<Arc<zeron_mcp::http::McpHttpServer>>>,
    /// Set-once (first wins), cleared on runtime retirement: sessions and
    /// doc-host reference each other through Arcs, so this back-edge must be
    /// severable for a replaced engine graph to drop.
    doc_host: Mutex<Option<DocHost>>,
    runs: Mutex<HashMap<String, RunHandle>>,
    hubs: Mutex<HashMap<String, broadcast::Sender<JournaledEvent>>>,
    token_rates: Mutex<HashMap<String, LiveTokenRate>>,
    statuses: Mutex<HashMap<String, Session>>,
    sessions_tx: watch::Sender<Vec<Session>>,
    activity_tx: OnceLock<watch::Sender<Vec<Session>>>,
    activity_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    thread_activity: watch::Sender<ThreadActivities>,
    /// Last dispatched request per chat — the steer→new-turn fallback re-derives its
    /// run config from this (chat config rows land with the workspace doc in M4).
    last_requests: Mutex<HashMap<String, RunRequest>>,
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
    tandem: crate::tandem::TandemRuns,
    /// Skips one reminder so a summary still over the floor cannot re-compact on its own continuation.
    agent_compacted: Mutex<std::collections::HashSet<String>>,
    compact_owed: Mutex<HashMap<String, String>>,
    compacted_owed: Mutex<HashMap<String, String>>,
    /// Claude chats whose compaction already got its note through the SessionStart hook.
    compacted_told: Mutex<HashSet<String>>,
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
    fresh_start_notices: Mutex<std::collections::HashSet<String>>,
    legacy_mcp_notice_sent: Mutex<std::collections::HashSet<String>>,
    titles: OnceLock<crate::titles::TitleGenerator>,
    predictions: Arc<crate::predictions::Predictions>,
    generated_images: OnceLock<(crate::uploads::Uploads, std::path::PathBuf)>,
    provider_instances: OnceLock<crate::provider_instances::ProviderInstancesStore>,
    /// [`crate::Repos::scratch_root`]; bare tests fall back to
    /// `~/.zeron/scratch`.
    scratch_root: OnceLock<std::path::PathBuf>,
    turn_listener: OnceLock<TurnListener>,
    work_trees: OnceLock<crate::work_trees::WorkTrees>,
    computer: Mutex<Option<Arc<ComputerRuntime>>>,
    device_hub: Mutex<Option<Arc<crate::device_hub::DeviceHub>>>,
    resume_schedule: OnceLock<crate::resume_schedule::ResumeSchedule>,
    quota: Arc<crate::routing::quota::QuotaBook>,
    account_moves: tokio::sync::Mutex<()>,
    /// Per chat, the logins its turn has run out of; a turn that ends otherwise clears it.
    accounts_tried: Mutex<HashMap<String, HashSet<String>>>,
    /// Plugins whose native MCP servers local runs get (absent in bare tests).
    plugins: OnceLock<crate::plugins::Plugins>,
    mcp_servers: OnceLock<Arc<crate::mcp_servers::McpServers>>,
    warm: Mutex<HashMap<String, warm_start::WarmStart>>,
    warm_leases: Mutex<Option<(std::time::Duration, std::time::Duration)>>,
    delegations: OnceLock<crate::delegation::Delegations>,
    held_ends: Mutex<HashMap<String, HeldEnd>>,
    resuming: Mutex<std::collections::HashSet<String>>,
    runtime_waits: Mutex<HashMap<String, zeron_proto::SessionWaiting>>,
    cli_shim_ready: std::sync::atomic::AtomicBool,
    wait_state: Mutex<HashMap<String, ChatWaitState>>,
    auth_dispatches: Mutex<HashMap<String, HashMap<Option<u64>, GrantDispatchBuffer>>>,
    dispatch_wakes: Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
}

#[derive(Debug, Clone)]
struct ObservedCliDispatch {
    #[allow(dead_code)]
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

const SESSION_IDLE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

const SUBAGENT_SILENCE: std::time::Duration = std::time::Duration::from_secs(4 * 60 * 60);

pub const UNWATCHED_IDLE_STOP: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
struct Viewers {
    open: Mutex<HashMap<String, ViewState>>,
    changed: OnceLock<watch::Sender<u64>>,
}

#[derive(Default, Clone, Copy)]
struct ViewState {
    count: usize,
    left_at: Option<tokio::time::Instant>,
}

impl Viewers {
    fn sender(&self) -> &watch::Sender<u64> {
        self.changed.get_or_init(|| watch::channel(0).0)
    }

    fn bump(&self) {
        self.sender().send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    fn state(&self, chat_id: &str) -> ViewState {
        lock(&self.open).get(chat_id).copied().unwrap_or_default()
    }
}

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
#[path = "account_switch.rs"]
mod account_switch;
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
        let may_tandem = chat_id
            .and_then(|chat_id| self.workspace()?.chat(chat_id).ok().flatten())
            .is_none_or(|chat| chat.may_tandem());
        self.registry.tool_settings_state(
            devices,
            config.as_ref().map_or(&[][..], |c| &c.disabled_tools),
            config.as_ref().map(|c| c.harness),
            may_tandem,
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
            || (cfg!(target_os = "macos") && !disabled.contains(BROWSER_TOOL))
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
            (cfg!(target_os = "macos") && !disabled.contains(BROWSER_TOOL))
                .then_some(crate::computer::tools::native_browser::GUIDANCE),
            delegation_guidance
                .as_deref()
                .filter(|_| live(ToolGroup::Delegation)),
            delegation
                .instructions()
                .filter(|_| !disabled.contains("create_chat")),
            live(ToolGroup::Pages).then_some(zeron_proto::html_render::GUIDANCE),
            live(ToolGroup::Devices).then_some(crate::device_hub::DEVICE_TOOL_INSTRUCTIONS),
            (!disabled.contains(zeron_proto::ADVISOR_TOOL)).then_some(crate::advisor::GUIDANCE),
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
    fn limit_offer(
        &self,
        chat_id: &str,
        harness: HarnessId,
        resets_at: Option<i64>,
    ) -> Option<zeron_proto::LimitOffer> {
        let owner = self.doc_host()?.child_owner(chat_id)?;
        let offered: Vec<HarnessId> = self.registry.offered().iter().map(|d| d.id).collect();
        let now = now_ms();
        Some(crate::routing::quota::offer(
            &self.registry.routing_settings(),
            harness,
            owner.config.as_ref().map(crate::routing::target_of),
            &offered,
            &|id| self.route_quota(id, now),
            resets_at,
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
            config.as_ref().map(|c| c.harness),
            false,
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
        const BOT_RUNS: &str = "Unless their instructions say otherwise, one connected job you do yourself, in this chat, and independent parts go to child chats with create_chat when that pays, as set out below. Any job the person names a model for, however small, and any job they tell you to hand over, goes to a child; a job they tell you to do yourself, you do yourself.";
        const BOT_HANDS_OVER: &str = "Run a child on the harness and model the person names, else the one orchestrator_capabilities' notes fit to the job. The child knows nothing of this chat: write the whole task into its prompt, with whatever in your instructions and memory bears on it. When the person's message is itself the task, pass forward: true instead of rewriting it: the child gets their words and files as they sent them, and prompt carries only what you add. Tell the person in one line what you handed over and to which model, then end your turn. Its result wakes you. A child's result is a claim: confirm the part that matters before you pass it on. After work you did or handed over, report in a short message of your own, not a child's text, so the person can act without opening the child chat: where it landed (the commit, file or link), which chat did it, what has and has not been confirmed, and what you do next. Report each time something lands or a decision is theirs, without waiting to be asked.";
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
                        .or_else(|| call.html_render_thread())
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
        let relays = relays::Relays::restored(journal.relays());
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
                relays: Mutex::new(relays),
                goal_hosts: Mutex::new(goal_hosts),
                forked_at: Mutex::new(HashMap::new()),
                sidechat_contexts: Mutex::new(HashMap::new()),
                compacting: Mutex::new(std::collections::HashSet::new()),
                compaction_timed_out: Mutex::new(std::collections::HashSet::new()),
                agent_compacts: Mutex::new(agent_compacts),
                chat_moves: Mutex::new(chat_moves),
                chat_moves_resumed: std::sync::atomic::AtomicBool::new(false),
                mission_turns: Mutex::new(mission_turns),
                tandem: Default::default(),
                agent_compacted: Mutex::new(std::collections::HashSet::new()),
                compact_owed: Mutex::new(HashMap::new()),
                compacted_owed: Mutex::new(HashMap::new()),
                compacted_told: Mutex::new(HashSet::new()),
                work_tree_owed: Mutex::new(HashMap::new()),
                restart_owed: Mutex::new(HashMap::new()),
                ask_stops: Mutex::new(()),
                reviving: Mutex::new(std::collections::HashSet::new()),
                rejected_resumes: Mutex::new(HashMap::new()),
                fresh_start_notices: Mutex::new(std::collections::HashSet::new()),
                legacy_mcp_notice_sent: Mutex::new(std::collections::HashSet::new()),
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
                account_moves: tokio::sync::Mutex::default(),
                accounts_tried: Mutex::default(),
                plugins: OnceLock::new(),
                mcp_servers: OnceLock::new(),
                warm: Mutex::new(HashMap::new()),
                warm_leases: Mutex::new(None),
                delegations: OnceLock::new(),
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

    pub(crate) fn note_handed(&self, chat_id: &str, handed: AgentEvent) -> bool {
        self.turn_in_flight(chat_id) && self.inject_event(chat_id, handed)
    }

    pub(crate) fn refresh_delegated(&self, chat_id: &str) {
        self.inner.refresh_delegated(chat_id);
    }

    pub(crate) fn stopped_at(&self, chat_id: &str) -> Option<chrono::DateTime<Utc>> {
        self.inner.stopped_at(chat_id)
    }

    pub(crate) fn stop_delegated(&self, chat_id: &str) -> Vec<String> {
        let Some(delegations) = self.inner.delegations.get() else {
            return Vec::new();
        };
        let turn = self
            .turn_in_flight(chat_id)
            .then(|| self.inner.doc_host())
            .flatten()
            .map(|host| crate::delegation::current_turn(&host, chat_id));
        let held = delegations.waiting_on(chat_id, None).is_some();
        let stopped = delegations.stop_parent(chat_id, turn.as_deref());
        if held {
            lock(&self.inner.held_ends).remove(chat_id);
            if turn.is_none() && !self.turn_in_flight(chat_id) {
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

    pub(crate) fn heartbeat_and_next_in<'a>(
        &self,
        chat_ids: impl IntoIterator<Item = &'a str>,
    ) -> Option<std::time::Duration> {
        self.inner.touch_sessions_and_next_in(chat_ids)
    }

    #[cfg(test)]
    pub(crate) fn set_updated_at_for_tests(&self, chat_id: &str, updated_at: chrono::DateTime<Utc>) {
        if let Some(entry) = lock(&self.inner.statuses).get_mut(chat_id) {
            entry.updated_at = updated_at;
        }
    }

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
                .with_cwd(origin.cwd.clone())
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

    pub fn set_mcp_peer_authorizer(&self, auth: zeron_mcp::http::PeerAuthorizer) {
        if let Some(ep) = lock(&self.inner.mcp_endpoint).as_ref() {
            ep.set_peer_authorizer(auth);
        }
    }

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

    pub fn set_plugins(&self, plugins: crate::plugins::Plugins) {
        let _ = self.inner.plugins.set(plugins);
    }

    pub fn set_mcp_servers(&self, mcp_servers: Arc<crate::mcp_servers::McpServers>) {
        let _ = self.inner.mcp_servers.set(mcp_servers);
    }

    pub fn set_doc_host(&self, host: DocHost) {
        let mut slot = lock(&self.inner.doc_host);
        if slot.is_none() {
            *slot = Some(host);
        }
    }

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

    pub fn set_titles(&self, titles: crate::titles::TitleGenerator) {
        let _ = self.inner.titles.set(titles);
    }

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

    fn doc_to_read(&self, chat_id: &str) -> Result<Arc<ChatDocHandle>, EngineError> {
        let host = self
            .inner
            .doc_host()
            .ok_or_else(|| EngineError::Other("doc host not wired into sessions engine".into()))?;
        host.open_to_read(chat_id)
    }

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
        self.inner
            .edit_relays(|relays| relays.expect(chat_id, row, spawn, text));
    }

    pub fn relay_taken(&self, chat_id: &str, row: &str) {
        self.inner.edit_relays(|relays| relays.taken(chat_id, row));
    }

    pub fn relay_untaken(&self, chat_id: &str, row: &str) {
        self.inner
            .edit_relays(|relays| relays.untaken(chat_id, row));
    }

    pub fn relay_expected(&self, chat_id: &str, row: &str) -> bool {
        lock(&self.inner.relays).expects(chat_id, row)
    }

    pub fn waiting_relay(&self, chat_id: &str, row: &str) -> Option<(String, String)> {
        lock(&self.inner.relays)
            .waiting(chat_id, row)
            .map(|r| (r.spawn, r.text))
    }

    pub fn forget_relay(&self, chat_id: &str, row: &str) {
        self.inner.edit_relays(|relays| relays.forget(chat_id, row));
    }

    /// The restart ended the lead's CLI and every agent it ran, so a message it had not delivered never will be.
    fn settle_cut_off_relays(&self) {
        let Some(host) = self.inner.doc_host() else {
            return;
        };
        let cut_off = lock(&self.inner.relays).cut_off();
        for (chat_id, relay) in cut_off {
            host.settle_cut_off_relay(&chat_id, &relay.spawn, &relay.row, &relay.text);
            self.inner
                .edit_relays(|relays| relays.forget_cut_off(&chat_id, &relay.row));
        }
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

    pub fn steers_mid_turn(&self, harness: HarnessId) -> bool {
        self.inner
            .registry
            .descriptors()
            .iter()
            .find(|d| d.id == harness)
            .is_some_and(HarnessDescriptor::steers_mid_turn)
    }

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

    pub(crate) fn tandem(&self) -> &crate::tandem::TandemRuns {
        &self.inner.tandem
    }

    /// A Tandem chat's live run takes a message only as its planner: not while
    /// the executor works, nor while the run still carries the executor's model.
    /// A fresh dispatch gives the message to the planner instead.
    fn tandem_bars_steer(&self, chat_id: &str) -> bool {
        let Some(chat) = self
            .inner
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten())
            .filter(|chat| chat.tandem().is_some())
        else {
            return false;
        };
        if self.inner.tandem.executing(chat_id) {
            return true;
        }
        let Some(config) = chat.config else {
            return false;
        };
        lock(&self.inner.runs).get(chat_id).is_some_and(|h| {
            let live = &h.runtime_config.request;
            live.model != config.model
                || live.reasoning != config.reasoning
                || live.model_options != config.model_options
        })
    }

    /// A Tandem hop that will not run after all: the turn before it was the work's end.
    pub(crate) fn tandem_stalled(&self, chat_id: &str, plan: bool) {
        self.inner.tandem.stalled(chat_id, plan);
        self.inner.refresh_delegated(chat_id);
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

    pub fn stop_waiting(&self, chat_id: &str) -> bool {
        let Some(turn) = lock(&self.inner.runs).get(chat_id).map(|h| h.turn.clone()) else {
            return false;
        };
        turn.clear_awaited();
        true
    }

    /// Show a background command `chat_id`'s agent started with
    /// `run_command` (here or on another device) on its session row, with
    /// its runtime's own background processes ([`crate::commands::Commands::follow`]).
    pub fn show_command(&self, chat_id: &str, command: crate::commands::CommandTask) {
        lock(&self.inner.command_tasks)
            .entry(chat_id.to_owned())
            .or_default()
            .push(command);
        self.inner.publish_background_tasks(chat_id);
    }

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

    pub fn hide_command(&self, chat_id: &str, task_id: &str) {
        let device = lock(&self.inner.command_tasks)
            .get(chat_id)
            .and_then(|commands| commands.iter().find(|c| c.task.id == task_id))
            .map(|c| (c.device.clone(), c.id.clone()));
        if let Some((device, id)) = device {
            self.retain_commands(chat_id, &device, |shown| shown != id);
        }
    }

    pub fn shown_command(&self, chat_id: &str, id: &str) -> Option<crate::commands::CommandTask> {
        lock(&self.inner.command_tasks)
            .get(chat_id)?
            .iter()
            .find(|c| c.id == id)
            .cloned()
    }

    /// Shown on its session row, or waited on after its turn.
    pub fn follows_commands(&self, chat_id: &str, device: &Option<String>) -> bool {
        lock(&self.inner.command_tasks)
            .get(chat_id)
            .is_some_and(|commands| commands.iter().any(|c| &c.device == device))
            || self
                .inner
                .delegations
                .get()
                .is_some_and(|d| !d.running_commands(chat_id, device).is_empty())
    }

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

    pub async fn read_tool_output(
        &self,
        doc_id: &str,
        tool_id: &str,
        requested_execution_key: Option<&str>,
        offset: u64,
    ) -> Result<zeron_proto::ToolOutputChunk, crate::tool_output::ToolOutputError> {
        if let Some(req) = requested_execution_key
            && req.is_empty()
        {
            return Err(crate::tool_output::ToolOutputError::NotAvailable);
        }
        let handle = self
            .doc_to_read(doc_id)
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
                if matching_parts.len() != 1 {
                    return Err(crate::tool_output::ToolOutputError::NotAvailable);
                }
                matching_parts.into_iter().next()
            }
        };
        let execution_key = match selected {
            None => return Err(crate::tool_output::ToolOutputError::NotAvailable),
            Some((_, _, true, _)) => return Err(crate::tool_output::ToolOutputError::NotACommand),
            Some((call, _, false, _))
                if !matches!(call, zeron_proto::ToolCall::Exec { .. } | zeron_proto::ToolCall::Mcp { .. }) =>
            {
                return Err(crate::tool_output::ToolOutputError::NotACommand);
            }
            Some((_, false, false, _)) => {
                return Err(crate::tool_output::ToolOutputError::NotFinished);
            }
            Some((_, true, false, None)) => {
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

    pub fn live_harness(&self, chat_id: &str) -> Option<HarnessId> {
        if !self.turn_in_flight(chat_id) {
            return None;
        }
        lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.harness_id)
    }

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

    pub fn live_run_update_pending(&self, chat_id: &str) -> bool {
        let harness = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.runtime_config.harness_id);
        harness.is_some_and(|harness| self.inner.registry.update_pending(harness))
    }

    pub fn live_run_steerable(&self, chat_id: &str) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.steerable && !h.retiring.load(std::sync::atomic::Ordering::Acquire))
    }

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

    pub(crate) fn journaled_tools(
        &self,
        chat_id: &str,
        wanted: HashSet<&str>,
        enough: usize,
    ) -> crate::advisor::JournaledTools {
        self.inner.journaled_tools(chat_id, wanted, enough)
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
        let found = self
            .inner
            .journal
            .events_rev_with(chat_id, &[part_id])
            .and_then(|mut events| {
                events
                    .find_map(|item| {
                        let event = match item {
                            Ok((_, AgentEvent::Subagent { event, .. })) => *event,
                            Ok((_, other)) => other,
                            Err(err) => return Some(Err(err)),
                        };
                        match event {
                            AgentEvent::ToolResult {
                                id,
                                diff: Some(diff),
                                ..
                            } if id == part_id => Some(Ok(diff)),
                            _ => None,
                        }
                    })
                    .transpose()
            });
        found.unwrap_or_else(|err| {
            tracing::warn!(chat = %chat_id, error = %err, "journal scan for tool diff failed");
            None
        })
    }

    /// Local experimental bootstrap. No Submit, empty user entry or title request.
    pub async fn start_idle(
        &self,
        chat_id: &str,
        request: RunRequest,
    ) -> Result<String, EngineError> {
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
        if zeron_proto::is_client_chat(chat_id) {
            return Err(EngineError::Other(
                "an outside client's chat runs no agent: the client reads what is sent to it".into(),
            ));
        }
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
        // `Some` on a Tandem chat: the leg of the row this message is, if it is a hand-off's.
        let tandem_leg = chat.as_ref().and_then(|chat| chat.tandem()).map(|pair| {
            // A wake is Zeron's, not the person's: it reaches the planner without starting the hand-off count again.
            let leg = message_id.as_deref().and_then(|id| {
                zeron_proto::tandem::leg_of(id).or_else(|| {
                    (id.starts_with(crate::delegation::WAKE_ROW)
                        || self.inner.tandem.take_zeron_row(chat_id, id))
                    .then_some(zeron_proto::tandem::TandemLeg::Planner)
                })
            });
            request.plan = false;
            if leg == Some(zeron_proto::tandem::TandemLeg::Executor) {
                request.reasoning = pair.reasoning;
                if request.model != pair.model {
                    request.model = pair.model.clone();
                    request.model_options = Default::default();
                }
            }
            leg
        });
        // Native-only catalog entries have no portable file fallback. Reject
        // cross-harness delivery before recording or routing the user turn.
        zeron_proto::invocation::validate_harness_invocations(&request.prompt, harness_id)
            .map_err(EngineError::Other)?;
        if let Some(id) = &message_id
            && self.inner.reviving(chat_id, id)
            && lock(&self.inner.runs).contains_key(chat_id)
        {
            self.inner.drop_revival(chat_id, id);
            tracing::info!(chat = %chat_id, "auto-resume skipped: the chat moved on");
            return Ok(String::new());
        }
        request.mcp = None;
        request.extra_mcp.clear();
        request.system_instructions = None;
        request.disable_native_subagents = false;
        self.label_computer_chat(chat_id);
        let (harness, instance_id) = self.inner.resolve_for_chat(chat_id, harness_id)?;
        let launch = self.inner.instance_launch(instance_id.as_deref());
        if !request.effective_access().is_full_access()
            && !chat.as_ref().is_some_and(|chat| chat.delegation.is_some())
            && crate::computer::activation::parse_computer_invocation(&request.prompt).is_some()
        {
            self.write_system_note(
                chat_id,
                "Computer needs Full access",
                Some("Set this chat to Full access, then send it again. The browser works in every access mode."),
            );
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
                h.turn.clone(),
                h.turn_state.clone(),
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
            turn,
            turn_state,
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
                return if route == Some(false) && harness_id == HarnessId::Codex {
                    Ok(run_id)
                } else {
                    Err(EngineError::Other("incompatible live runtime".into()))
                };
            }
            // A Tandem executor's turn takes no message as a plain steer, even when the pair shares one model.
            let route = if (route == Some(false)
                && tandem_leg.is_some()
                && self.inner.tandem.executing(chat_id))
                || self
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
                if tandem_leg == Some(None) {
                    self.inner.tandem.person_first(chat_id);
                }
                let handle = self.doc_handle(chat_id)?;
                bootstrap =
                    self.warm_fork_history(chat_id, harness_id, &request.prompt, &history_sent);
                let delivered = bootstrap.as_deref().unwrap_or(&request.prompt);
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
                    attachments: request.attachments.clone(),
                    config: reconfigure.then(|| Box::new(request.clone())),
                };
                if let Ok(permit) = steer_tx.reserve().await {
                    self.reset_allowance(chat_id, &run_id);
                    // Commit the reserved slot atomically with the update
                    // marker. An accepted update releases the slot instead, and
                    // the prompt takes the fresh-run path behind the update.
                    match self.inner.registry.while_update_clear(harness_id, || {
                        let mut st = lock(&turn_state);
                        let mut pending = lock(&ledger);
                        if pending.closed {
                            return Ok(false);
                        }
                        handle.write_user_message(&user_id, &request.prompt, now_ms())?;
                        self.inner.note_tandem_start(chat_id, &handle, &user_id);
                        let scoped = turn.generation_scoped_stop();
                        let turn_gen = st.assign_steer_generation(scoped);
                        if scoped {
                            turn.record_steer_gen(&user_id, turn_gen);
                        }
                        pending.entries.push_back(RoutedSteer {
                            prompt: request.prompt.clone(),
                            message_id: user_id.clone(),
                            attachments: request.attachments.clone(),
                            computer_control: turn_computer,
                            fork_history: bootstrap.is_some(),
                            after_stop: retiring.load(std::sync::atomic::Ordering::Acquire),
                            request: Some(Box::new(request.clone())),
                            turn_gen,
                        });
                        permit.send(message);
                        Ok::<bool, EngineError>(true)
                    }) {
                        Some(Ok(true)) => true,
                        Some(Ok(false)) => false,
                        Some(Err(err)) => {
                            self.inner.restore_owed(chat_id, owed);
                            return Err(err);
                        }
                        None => false,
                    }
                } else {
                    false
                }
            } else {
                false
            };
            if accepted {
                if let Some(leg) = tandem_leg {
                    self.inner.tandem.message(chat_id, leg);
                }
                if reconfigure {
                    if let Some(h) = lock(&self.inner.runs)
                        .get_mut(chat_id)
                        .filter(|h| h.run_id == run_id)
                    {
                        h.runtime_config.request = request.clone();
                    }
                    lock(&self.inner.last_requests).insert(chat_id.to_string(), request.clone());
                }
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
                let reclaimed = {
                    let mut ledger = lock(&ledger);
                    let before = ledger.entries.len();
                    ledger.entries.retain(|s| s.message_id != user_id);
                    ledger.entries.len() != before
                };
                if !reclaimed {
                    self.inner.note_message(chat_id, &request.prompt);
                    return Ok(run_id);
                }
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

        if let Some(id) = &message_id
            && lock(&self.inner.cancelled_sends)
                .get_mut(chat_id)
                .is_some_and(|ids| ids.remove(id))
        {
            tracing::info!(chat = %chat_id, "message cancelled by a later Stop: not dispatched");
            return Ok(String::new());
        }
        // After the old runtime is gone: its end is not this turn's.
        if let Some(leg) = tandem_leg {
            self.inner.tandem.message(chat_id, leg);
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
        if !idle && revival.is_none() && !startup_retry && spawn_attempt == 0 {
            lock(&self.inner.accounts_tried).remove(chat_id);
            self.inner.journal.clear_resume_attempts(chat_id);
        }
        if !idle {
            handle.write_user_message(&user_id, &request.prompt, now_ms())?;
            self.inner.note_tandem_start(chat_id, &handle, &user_id);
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
                idle,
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
        if harness_id == HarnessId::ClaudeCode && controls.hook_command.is_some() {
            let (inner, chat_id) = (Arc::downgrade(&self.inner), chat_id.to_owned());
            controls.turn.note_after_tool =
                Some(Arc::new(move || inner.upgrade()?.mid_turn_nudge(&chat_id)));
        }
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

        let superseded = revival.is_some()
            && handle
                .doc()
                .read_entries()
                .unwrap_or_default()
                .iter()
                .rev()
                .find(|entry| entry.role == MessageRole::User)
                .is_some_and(|entry| entry.id != user_id);
        let mut runs = lock(&self.inner.runs);
        let stops = self.inner.user_stop_count(chat_id);
        let moved_on = superseded || (revival.is_some() && runs.contains_key(chat_id));
        let stopped = stops_seen.is_some_and(|seen| seen != stops);
        let shutting_down = stops_seen.is_some()
            && self
                .inner
                .shutting_down
                .load(std::sync::atomic::Ordering::Acquire);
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
        if !idle {
            self.inner.note_message(chat_id, &request.prompt);
            self.inner.predictions.clear(chat_id);
        }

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
        let handle = self.doc_to_read(chat_id).ok()?;
        self.inner.fork_history_prompt(
            chat_id,
            handle.doc(),
            harness_id,
            prompt,
            None,
            ProviderSession::Continued(session.as_deref()),
        )
    }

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
        if self.tandem_bars_steer(chat_id) {
            return Ok(SteerOutcome::NotSteerable);
        }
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
                    h.turn.clone(),
                    h.turn_state.clone(),
                    h.routed_steers.clone(),
                    h.runtime_config.request.computer_control,
                    h.fork_history_sent.clone(),
                    h.retiring.clone(),
                    h.credential.clone(),
                )
            });
        let Some((
            run_id,
            harness_id,
            steer_tx,
            turn,
            turn_state,
            ledger,
            run_computer,
            history_sent,
            retiring,
            credential,
        )) = target
        else {
            return Ok(SteerOutcome::NotSteerable);
        };
        if harness_id == HarnessId::Codex
            && self
                .credential_changed(chat_id, harness_id, credential.as_deref())
                .await
        {
            return Ok(SteerOutcome::NotSteerable);
        }
        zeron_proto::invocation::validate_harness_invocations(prompt, harness_id)
            .map_err(EngineError::Other)?;
        let user_id = message_id.unwrap_or_else(new_id);
        let turn_computer = computer_control.unwrap_or(run_computer);
        let bootstrap = self.warm_fork_history(chat_id, harness_id, prompt, &history_sent);
        let delivered = bootstrap.as_deref().unwrap_or(prompt);
        let sent_with = self.last_request(chat_id).map(|mut request| {
            request.prompt = prompt.to_string();
            request.attachments = attachments.to_vec();
            Box::new(request)
        });
        let handle = self.doc_handle(chat_id)?;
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
        let Ok(permit) = steer_tx.reserve().await else {
            self.inner.restore_owed(chat_id, owed);
            return Ok(SteerOutcome::NotSteerable);
        };
        match self.inner.registry.while_update_clear(harness_id, || {
            let mut st = lock(&turn_state);
            let mut pending = lock(&ledger);
            if pending.closed {
                return Ok(false);
            }
            handle.write_user_message(&user_id, prompt, issued_at.min(now_ms()))?;
            self.inner.note_tandem_start(chat_id, &handle, &user_id);
            let scoped = turn.generation_scoped_stop();
            let turn_gen = st.assign_steer_generation(scoped);
            if scoped {
                turn.record_steer_gen(&user_id, turn_gen);
            }
            pending.entries.push_back(RoutedSteer {
                prompt: prompt.to_string(),
                message_id: user_id.clone(),
                attachments: attachments.to_vec(),
                computer_control: turn_computer,
                fork_history: bootstrap.is_some(),
                after_stop: retiring.load(std::sync::atomic::Ordering::Acquire),
                request: sent_with,
                turn_gen,
            });
            permit.send(message);
            Ok::<bool, EngineError>(true)
        }) {
            None => {
                self.inner.restore_owed(chat_id, owed);
                return Ok(SteerOutcome::DeferredByUpdate);
            }
            Some(Err(err)) => {
                self.inner.restore_owed(chat_id, owed);
                return Err(err);
            }
            Some(Ok(false)) => {
                self.inner.restore_owed(chat_id, owed);
                return Ok(SteerOutcome::NotSteerable);
            }
            Some(Ok(true)) => {}
        }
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
        let reclaimed = {
            let mut ledger = lock(&ledger);
            let before = ledger.entries.len();
            ledger.entries.retain(|s| s.message_id != user_id);
            ledger.entries.len() != before
        };
        if reclaimed {
            self.inner.restore_owed(chat_id, owed);
            return Ok(SteerOutcome::NotSteerable);
        }
        self.inner.note_message(chat_id, prompt);
        Ok(SteerOutcome::Accepted)
    }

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
                && (h.open_tools.load(Acquire) > 0 || h.turn.running_tool())
                && !h.turn.awaits_subagent()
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
    /// ([`SteerOutcome::WaitsForTurnEnd`]). Otherwise, and while the turn waits
    /// on a subagent the stop would end
    /// ([`zeron_harness::TurnControl::awaits_subagent`]), it is an ordinary
    /// steer ([`Self::steer_at`]), read at the next step boundary. Nothing here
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
        if self.tandem_bars_steer(chat_id) {
            return Ok(SteerOutcome::NotSteerable);
        }
        self.inner.tandem.person_first(chat_id);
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
        use std::sync::atomic::Ordering::Acquire;
        const STOP_SETTLE: std::time::Duration = std::time::Duration::from_secs(15);
        let in_flight = self.turn_in_flight(chat_id);
        let target = {
            let runs = lock(&self.inner.runs);
            runs.get(chat_id)
                .filter(|h| {
                    h.stops_turn_in_place && h.started.load(Acquire) && !h.retiring.load(Acquire)
                })
                .and_then(|h| {
                    let mut st = lock(&h.turn_state);
                    let target_gen = st.stop_target(in_flight)?;
                    st.redeliver_on_stop_gen = Some(target_gen);
                    signal_stop(&h.turn, target_gen);
                    Some((
                        h.run_id.clone(),
                        h.turn_state.clone(),
                        target_gen,
                    ))
                })
        };
        let Some((run_id, turn_state, target_gen)) = target else {
            return TurnStop::NotStopped;
        };
        self.note_user_stop(chat_id);
        let deadline = tokio::time::Instant::now() + STOP_SETTLE;
        while tokio::time::Instant::now() < deadline {
            if !self.is_live(chat_id, &run_id) {
                return TurnStop::NotStopped;
            }
            let settled = {
                let st = lock(&turn_state);
                !st.active || st.generation != target_gen
            };
            if settled {
                return TurnStop::Stopped;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        {
            let mut st = lock(&turn_state);
            if st.redeliver_on_stop_gen == Some(target_gen) {
                st.redeliver_on_stop_gen = None;
            }
        }
        tracing::warn!(chat = %chat_id, "a steer's turn stop did not settle; it waits for the turn");
        TurnStop::Unsettled
    }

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

    pub async fn stop_turn(&self, chat_id: &str) -> Result<bool, EngineError> {
        const STOP_SETTLE: std::time::Duration = std::time::Duration::from_secs(15);
        enum StopTarget {
            Terminate,
            Idle,
            InPlace {
                run_id: String,
                parked: Vec<oneshot::Sender<Vec<UserInputAnswer>>>,
                turn_state: Arc<Mutex<TurnState>>,
                target_gen: u64,
            },
        }
        let in_flight = self.turn_in_flight(chat_id);
        let target = {
            let runs = lock(&self.inner.runs);
            match runs.get(chat_id).filter(|h| {
                h.stops_turn_in_place && h.started.load(std::sync::atomic::Ordering::Acquire)
            }) {
                None => StopTarget::Terminate,
                Some(h) => {
                    let mut st = lock(&h.turn_state);
                    match st.stop_target(in_flight) {
                        None => StopTarget::Idle,
                        Some(target_gen) => {
                            st.stop_requested_gen = Some(target_gen);
                            // Detach pending input resolvers owned by the stopped generation BEFORE
                            // signaling the harness so a preserved post-Stop steer (target_gen + 1)
                            // can never have its newly registered question cancelled by this Stop.
                            let drain_through = if h.turn.generation_scoped_stop() {
                                target_gen
                            } else {
                                u64::MAX
                            };
                            let parked =
                                drain_pending_inputs_up_to(&h.pending_inputs, drain_through);
                            signal_stop(&h.turn, target_gen);
                            StopTarget::InPlace {
                                run_id: h.run_id.clone(),
                                parked,
                                turn_state: h.turn_state.clone(),
                                target_gen,
                            }
                        }
                    }
                }
            }
        };
        let (run_id, parked, turn_state, target_gen) = match target {
            StopTarget::Terminate => {
                self.note_user_stop(chat_id);
                return self.terminate(chat_id).await;
            }
            StopTarget::Idle => return Ok(false),
            StopTarget::InPlace {
                run_id,
                parked,
                turn_state,
                target_gen,
            } => (run_id, parked, turn_state, target_gen),
        };
        self.note_user_stop(chat_id);
        for tx in parked {
            let _ = tx.send(Vec::new());
        }
        let deadline = tokio::time::Instant::now() + STOP_SETTLE;
        while tokio::time::Instant::now() < deadline {
            if !self.is_live(chat_id, &run_id) {
                return Ok(true);
            }
            let settled = {
                let st = lock(&turn_state);
                !st.active || st.generation != target_gen
            };
            if settled {
                return Ok(true);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tracing::warn!(chat = %chat_id, "turn stop did not settle; tearing the runtime down");
        self.terminate(chat_id).await
    }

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
        {
            let _order = lock(&ledger);
            retiring.store(true, std::sync::atomic::Ordering::Release);
        }
        let _ = cancel.send(true);
        // Unpark questions before harness teardown, which can await them.
        let parked: Vec<_> = lock(&pending).drain().map(|(_, input)| input.tx).collect();
        for tx in parked {
            let _ = tx.send(Vec::new());
        }
        token.cancel();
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
            .doc_to_read(chat_id)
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

    /// What Zeron kept from before a Claude Code compaction, handed to the agent by a
    /// SessionStart hook as soon as the compaction ends, in the middle of a turn too.
    pub fn compacted_note(&self, chat_id: &str) -> Option<String> {
        let queued = lock(&self.inner.runs)
            .get(chat_id)
            .map(|h| h.compaction.clone());
        let focus = queued.and_then(|queued| lock(&queued).as_ref()?.note.focus.clone());
        // The hook reaches the agent inside its turn: cancelled anywhere else, its continueWith would be lost.
        let cancelled = self
            .inner
            .cancel_agent_compact(chat_id, "the chat compacted on its own")
            .then(|| lock(&self.inner.compact_owed).remove(chat_id))
            .flatten();
        let room = CLAUDE_LEDGER_CHARS.saturating_sub(cancelled.as_ref().map_or(0, String::len));
        let kept = self.inner.compacted_ledger(chat_id, focus.as_deref(), room);
        let note: Vec<String> = cancelled.into_iter().chain(kept).collect();
        if note.is_empty() {
            return None;
        }
        lock(&self.inner.compacted_told).insert(chat_id.to_string());
        Some(note.join("\n\n"))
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
        let handle = self.inner.doc_host()?.open_local(chat_id).ok()?;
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
            self.inner
                .owe_compacted_note(handle.chat_id(), harness.id(), note.focus.as_deref());
            let written = record_compaction(
                handle.doc(),
                &self.inner.device_id,
                note,
                pre_tokens,
                post_tokens,
                0,
            )?;
            attach_compaction_summary(&self.inner, harness, handle.chat_id(), written);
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
        let entries = self.doc_to_read(source_chat_id)?.doc().read_entries()?;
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
        let history = bounded_source_copy(&entries, SIDECHAT_CONTEXT_BUDGET_CHARS, None);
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

    pub(crate) fn revival_pending(&self, chat_id: &str) -> bool {
        lock(&self.inner.revivals_starting).contains(chat_id)
    }

    pub fn inject_event(&self, chat_id: &str, event: AgentEvent) -> bool {
        lock(&self.inner.runs)
            .get(chat_id)
            .is_some_and(|h| h.engine_tx.send(event).is_ok())
    }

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
        let st = lock(&run.turn_state);
        lock(&run.pending_inputs).insert(
            request_id.to_owned(),
            PendingInput {
                turn_gen: st.input_generation(&run.turn),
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
            sandbox: run.runtime_config.request.sandbox,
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
            .doc_to_read(chat_id)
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

    /// Whether a turn gets the `computer` tool: switched on, or asked for by this message, in a
    /// chat with full access (as `agent_gate` rules its calls).
    pub fn resolve_computer_control(
        &self,
        chat_id: &str,
        doc_generation: u64,
        text: &str,
        user_authored: bool,
        stamped_generation: Option<u64>,
    ) -> bool {
        self.computer().is_some_and(|computer| {
            computer.resolve_computer_control(
                chat_id,
                doc_generation,
                text,
                user_authored,
                stamped_generation,
            )
        }) && self
            .inner
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id))
            .is_none_or(|config| config.access.is_full_access())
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

    pub fn recover_stale(&self) -> Result<usize, EngineError> {
        const MAX_AUTO_RESUME: u32 = 3;
        const RESUME_FRESH_MS: i64 = 12 * 60 * 60 * 1000;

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
        self.settle_cut_off_relays();
        let mut recovered = 0usize;
        for (chat_id, shutdown_at) in cut_off {
            self.inner.journal.clear_shutdown_interrupt(&chat_id);
            if lock(&self.inner.runs).contains_key(&chat_id) {
                continue;
            }
            let crashed = shutdown_at.is_none();
            let stopped = self.inner.journal.user_stopped(&chat_id);
            self.inner.journal.clear_user_stop(&chat_id);
            let handle = self.doc_handle(&chat_id)?;
            if let Some((session_id, cwd, Some(owner))) =
                self.inner.journal_harness_session(&chat_id)
            {
                self.inner
                    .cache_harness_session(&chat_id, &session_id, &cwd, owner);
            }
            let entries = handle.doc().read_entries().unwrap_or_default();
            // (A Compare's prompt is answered in its children's chats, never by this chat's agent.)
            let compare_prompt =
                |e: &SessionMessageEntry| zeron_proto::compare::compare_of_entry(&e.id).is_some();
            let prompt = entries
                .iter()
                .rev()
                .find(|e| e.role == MessageRole::User)
                .filter(|e| !compare_prompt(e))
                .and_then(|e| {
                    e.parts.iter().find_map(|p| match p {
                        MessagePart::Text { text, .. } => {
                            Some((e.id.clone(), text.clone(), e.from_chat_id.is_none()))
                        }
                        _ => None,
                    })
                });
            let now = now_ms();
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
                            (crate::computer::activation::parse_computer_invocation(text).is_some()
                                || !native_command(text, *harness_id))
                                // Its agent ended with the restart: Claude Code would resume that closed work.
                                && zeron_proto::agent_messages::relayed(text).is_none()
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
            let stamped = handle.mark_abandoned_streams(&note)?.len();
            if stamped == 0 && pickup != Pickup::Resume && !stopped && !(crashed && tail.finished) {
                if let Some(last) = entries
                    .last()
                    .filter(|e| e.role == MessageRole::User && !compare_prompt(e))
                {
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
            let continuation = (tail.reached_provider && answered_in(&entries, &user_id))
                .then(|| revival_prompt(&prompt_text, CUT_BY_RESTART));
            lock(&self.inner.revivals).insert(
                chat_id.clone(),
                Revival {
                    message_id: user_id.clone(),
                    continuation,
                },
            );
            lock(&self.inner.revivals_starting).insert(chat_id.clone());
            request.resume = None;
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
                    if let Ok(handle) = host.open(&chat_id) {
                        request.computer_control = sessions.resolve_computer_control(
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
            let live: Vec<String> = lock(&self.inner.runs).keys().cloned().collect();
            for chat_id in live {
                if self.turn_in_flight(&chat_id) {
                    self.inner.journal.note_user_stop(&chat_id);
                }
            }
        }
        let (chats, harnesses): (Vec<String>, HashSet<HarnessId>) = lock(&self.inner.runs)
            .iter()
            .map(|(chat_id, run)| (chat_id.clone(), run.runtime_config.harness_id))
            .unzip();
        futures::future::join_all(chats.into_iter().map(|chat_id| async move {
            if let Err(err) = self.terminate(&chat_id).await {
                tracing::warn!(chat = %chat_id, error = %err, "shutdown interrupt failed");
            }
        }))
        .await;
        self.inner.journal.flush_all();
        // A run ends before its harness has taken the process down; the lease goes after it.
        let gone = harnesses
            .into_iter()
            .map(|harness| self.inner.registry.update_lease(harness));
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            futures::future::join_all(gone),
        )
        .await;
    }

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

const COMPARE_BOUNDARY_INSTRUCTION: &str = "The person sent this request to several agents at once, and you are one of them, in a chat of your own and, when the project uses git, a worktree of your own. The conversation below is from the chat they asked in: treat it as reference-only context. Its tool calls ran in that chat's folder, which can hold changes yours does not: work on the files in your own folder, and read them there before you rely on what a tool call shows; for a result marked \"not kept\", make the call yourself if you need it. Do the request in the latest user message yourself. Leave your changes in this folder; if the person keeps your answer, Zeron commits and merges them.";

fn compare_prompt(typed: &str, source_copy: &str) -> String {
    let mut prompt =
        format!("<compare_boundary>\n{COMPARE_BOUNDARY_INSTRUCTION}\n</compare_boundary>\n\n");
    if !source_copy.is_empty() {
        prompt.push_str(&format!(
            "<compare_context>\n{source_copy}\n</compare_context>\n\n"
        ));
    }
    prompt.push_str(&format!(
        "<latest_user_message>\n{typed}\n</latest_user_message>"
    ));
    prompt
}

/// How much of the source transcript a sidechat's first turn carries.
const SIDECHAT_CONTEXT_BUDGET_CHARS: usize = 48_000;

/// What a Compare child gets of the source chat's tool calls, beside its messages.
const COMPARE_TOOLS_BUDGET_CHARS: usize = 48_000;
const COMPARE_TOOL_OUTPUT_CAP: usize = 4_000;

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
/// With `tools`, the newest tool calls stand between the messages, on a
/// budget of their own so that they never push a message out.
fn bounded_source_copy(
    entries: &[SessionMessageEntry],
    budget: usize,
    tools: Option<&crate::advisor::JournaledTools>,
) -> String {
    let mut selected: Vec<String> = Vec::new();
    let mut remaining = budget;
    let mut tools_remaining = COMPARE_TOOLS_BUDGET_CHARS;
    for entry in entries.iter().rev() {
        if remaining == 0 {
            break;
        }
        if entry.status == Some(MessageStatus::Streaming) {
            continue;
        }
        let role = match entry.role {
            MessageRole::User => "User",
            MessageRole::Assistant => "Assistant",
            MessageRole::System => match handoff_packet(entry) {
                Some(packet) => {
                    keep_tail(&mut selected, &mut remaining, packet_conversation(packet));
                    break;
                }
                None => continue,
            },
        };
        let split = |part: &MessagePart| tools.is_some() && matches!(part, MessagePart::Tool { .. });
        for run in entry.parts.chunk_by(|a, b| !split(a) && !split(b)).rev() {
            if let Some(block) = tools
                .and_then(|kept| crate::advisor::tool_block(&run[0], kept, COMPARE_TOOL_OUTPUT_CAP))
            {
                let block = crate::advisor::clip_middle(&block, 3 * COMPARE_TOOL_OUTPUT_CAP);
                match tools_remaining.checked_sub(block.chars().count()) {
                    Some(left) => {
                        tools_remaining = left;
                        selected.push(block);
                    }
                    None if tools_remaining > 0 => {
                        tools_remaining = 0;
                        selected.push("[earlier tool calls are left out]".into());
                    }
                    None => {}
                }
                continue;
            }
            let text = text_parts(run);
            if !text.is_empty() {
                keep_tail(&mut selected, &mut remaining, &format!("{role}: {text}"));
            }
        }
    }
    selected.reverse();
    selected.join("\n\n")
}

fn keep_tail(selected: &mut Vec<String>, remaining: &mut usize, text: &str) {
    if text.is_empty() || *remaining == 0 {
        return;
    }
    let separator = if selected.is_empty() { 0 } else { 2 };
    let retained = tail(text, *remaining);
    *remaining = remaining.saturating_sub(retained.chars().count() + separator);
    selected.push(retained);
}

fn tail(text: &str, chars: usize) -> String {
    let skip = text.chars().count().saturating_sub(chars);
    text.chars().skip(skip).collect()
}

fn text_parts(parts: &[MessagePart]) -> String {
    parts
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
        let compare = (!command)
            .then(|| self.doc_host()?.compare_context(chat_id, user_entry_id))
            .flatten();
        let wrapped = match compare {
            Some(compare) => {
                let mut wrapped = wrapped.unwrap_or_else(|| HarnessPrompt {
                    prompt: typed.to_owned(),
                    handoff: None,
                });
                wrapped.prompt = format!("{compare}\n\n{}", wrapped.prompt);
                Some(wrapped)
            }
            None => wrapped,
        };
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
        let tandem = (!command)
            .then(|| self.tandem_note(chat_id, harness_id, user_entry_id))
            .flatten();
        let Some(nudge) = self.context_nudge(
            chat_id,
            harness_id,
            command,
            &owed,
            mission.as_deref(),
            tandem.as_deref(),
        ) else {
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
        self.tandem.untell(chat_id);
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

    fn edit_relays<R>(&self, edit: impl FnOnce(&mut relays::Relays) -> R) -> R {
        let mut relays = lock(&self.relays);
        let before = relays.clone();
        let result = edit(&mut relays);
        if *relays != before {
            self.journal.save_relays(&relays.saved());
        }
        result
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
        let handle = self.doc_host()?.open_to_read(chat_id).ok()?;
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
    fn cancel_agent_compact(&self, chat_id: &str, why: &str) -> bool {
        let pending = lock(&self.agent_compacts).get(chat_id).cloned();
        if let Some(request) = pending
            && !lock(&self.compacting).contains(chat_id)
        {
            self.drop_agent_compact(chat_id, &request, why);
            tracing::info!(chat = %chat_id, why, "agent compaction cancelled");
            return true;
        }
        false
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
            if let Some(pair) = chat.tandem() {
                lines.push(format!(
                    "- {}",
                    zeron_proto::tandem::compacted_line(
                        pair.executor_name(),
                        self.tandem.executing(chat_id)
                    )
                ));
            }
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

    fn work_dir(&self, chat_id: &str) -> Option<String> {
        let chat = self.workspace()?.chat(chat_id).ok().flatten()?;
        match chat.work_tree {
            Some(tree) => Some(tree.path),
            None => chat.cwd,
        }
    }

    /// Runs before the compaction's own record is written, so the doc's records are the earlier ones.
    fn owe_compacted_note(&self, chat_id: &str, harness_id: HarnessId, focus: Option<&str>) {
        self.tandem.untell(chat_id);
        if harness_id == HarnessId::ClaudeCode && lock(&self.compacted_told).remove(chat_id) {
            return;
        }
        if let Some(note) = self.compacted_ledger(chat_id, focus, LEDGER_CHARS) {
            lock(&self.compacted_owed).insert(chat_id.to_string(), note);
        }
    }

    /// Built from the chat's doc and its folder each time, never from an earlier summary.
    fn compacted_ledger(&self, chat_id: &str, focus: Option<&str>, max: usize) -> Option<String> {
        let entries = self
            .doc_host()
            .and_then(|host| host.open(chat_id).ok())
            .and_then(|handle| handle.doc().read_entries().ok())
            .unwrap_or_default();
        let mut lines = Vec::new();
        if let Some(focus) = focus {
            lines.push(format!(
                "- The compaction was asked to keep: {}",
                clip_chars(focus, 2_000)
            ));
        }
        let earlier: Vec<String> = entries
            .iter()
            .flat_map(|entry| &entry.parts)
            .filter_map(|part| match part {
                MessagePart::Compaction { record, .. } => record.focus.as_deref(),
                _ => None,
            })
            .map(|focus| {
                format!(
                    "  - {}",
                    clip_chars(&zeron_proto::view::single_line(focus), 300)
                )
            })
            .collect();
        if !earlier.is_empty() {
            lines.push(format!(
                "- Earlier compactions of this chat were asked to keep, oldest first:\n{}",
                earlier[earlier.len().saturating_sub(5)..].join("\n")
            ));
        }
        lines.extend(self.kept_state(chat_id));
        let dir = self.work_dir(chat_id);
        if let Some(dir) = &dir {
            let files = uncommitted_files(dir);
            if !files.is_empty() {
                lines.push(format!("- Not committed: {}", listed(&files, files.len())));
            }
        }
        lines.extend(work_trail(&entries, dir.as_deref()));
        let used: usize = lines.iter().map(|line| line.len() + 1).sum();
        let messages = person_messages(&entries, max.saturating_sub(used + 400).min(12_000));
        if !messages.is_empty() {
            lines.push(format!(
                "- The person's messages in this chat, oldest first, word for word up to each cut:\n{}",
                messages.join("\n")
            ));
        }
        if lines.is_empty() {
            return None;
        }
        let config = self
            .workspace()
            .and_then(|workspace| workspace.chat_config(chat_id));
        if !self.tool_disabled(config.as_ref(), "read_thread") {
            lines.push(format!(
                "- Earlier turns in full: read_thread with threadId {chat_id}"
            ));
        }
        Some(format!(
            "This chat's context was just compacted, and its summary may have lost details. What Zeron kept from before it:\n{}",
            lines.join("\n")
        ))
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
        tandem: Option<&str>,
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
                        "This chat is long. Before answering, decide what this message's work needs from the chat so far: the conversation itself, or only what it concluded. The conversation, as with any follow-up question or change to what was just done: do not compact. Only the conclusions, as with a new task or topic or the next stage after a finished one, and the current work is finished: call compact first, with the message as continueWith and those conclusions in focus, and do nothing else this turn; it runs after the turn ends. Unsure: do not compact. New task or topic that does not need this chat, and the current work is unfinished: do not do it here and do not compact. If it can be briefed in full and only its result matters, call create_chat and report the result here. If the person will have to steer it, call create_thread with what it needs to know and say here where it went."
                    } else {
                        "This chat is long. Before answering, decide what this message's work needs from the chat so far: the conversation itself, or only what it concluded. The conversation, as with any follow-up question or change to what was just done: do not compact. Only the conclusions, as with a new task or topic or the next stage after a finished one: call compact first, with the message as continueWith and those conclusions in focus, and do nothing else this turn; it runs after the turn ends. Unsure: do not compact."
                    }
                    .to_string()
                })
        };
        let findings = self.findings_reminder(chat_id);
        let pages = self.doc_host().and_then(|host| host.pages_reminder(chat_id));
        let lines: Vec<&str> = [
            owed.compacted.as_deref(),
            owed.note.as_deref(),
            owed.work_tree.as_deref(),
            owed.restart.as_deref(),
            mission,
            tandem,
            findings.as_deref(),
            pages.as_deref(),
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

    /// Over a reply that begins, the line saying its agent has the planner's part.
    fn write_tandem_start(&self, chat_id: &str) {
        if let Some(start) = self.tandem.take_start(chat_id)
            && let Some(handle) = self.doc_host().and_then(|host| host.open(chat_id).ok())
            && let Err(err) = handle.write_tandem_start(start, now_ms())
        {
            tracing::warn!(chat = %chat_id, error = %err, "tandem line write failed");
        }
    }

    fn note_tandem_start(&self, chat_id: &str, handle: &ChatDocHandle, user_entry_id: &str) {
        use zeron_proto::tandem::{self, TandemAgent, TandemStart};
        if tandem::leg_of(user_entry_id).is_some() {
            return;
        }
        let chat = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok().flatten());
        let Some((chat, pair, config)) = chat.as_ref().and_then(|chat| {
            Some((chat, chat.tandem()?, chat.config.as_ref()?))
        }) else {
            self.tandem.off(chat_id);
            return;
        };
        let start = TandemStart {
            planner: TandemAgent {
                harness: config.harness.as_str().to_owned(),
                model: config.model.clone(),
            },
            executor: TandemAgent {
                harness: pair.harness.as_str().to_owned(),
                model: pair.model.clone(),
            },
            device: chat.tandem_device().map(str::to_owned),
            no_handoff: self.tool_disabled(Some(config), tandem::HANDOFF_TOOL),
        };
        let said = || {
            let entries = handle.doc().read_entries().ok()?;
            entries.iter().rev().flat_map(|entry| &entry.parts).find_map(|part| match part {
                MessagePart::TandemStart { record, .. } => Some(record.clone()),
                _ => None,
            })
        };
        self.tandem.starts(chat_id, start, said);
    }

    fn tandem_note(
        &self,
        chat_id: &str,
        harness_id: HarnessId,
        user_entry_id: &str,
    ) -> Option<String> {
        use zeron_proto::tandem;
        let chat = self.workspace()?.chat(chat_id).ok().flatten()?;
        let Some(pair) = chat.tandem() else {
            return self
                .tandem
                .untell(chat_id)
                .then(|| tandem::MODE_OFF.to_owned());
        };
        if tandem::leg_of(user_entry_id) == Some(tandem::TandemLeg::Executor) {
            return Some(tandem::executor_note());
        }
        let own_chat = chat.tandem_device().is_some()
            || chat
                .config
                .as_ref()
                .is_some_and(|config| config.harness != pair.harness);
        let executor = pair.executor_name();
        let full = if self.tool_disabled(chat.config.as_ref(), tandem::HANDOFF_TOOL) {
            tandem::no_handoff_note(executor)
        } else {
            tandem::planner_note(executor, own_chat)
        };
        // An agent whose compactions Zeron cannot see may have lost the note at any time.
        let seen = self
            .resolve_for_chat(chat_id, harness_id)
            .is_ok_and(|(harness, _)| harness.compaction() != Compaction::None);
        let mut note = if self.tandem.tell(chat_id, &full) && seen {
            tandem::planner_reminder(executor)
        } else {
            full
        };
        if self.tandem.take_dropped(chat_id) {
            note.push_str(" The plan you handed off before this message did not run: a newer message reached you first. Hand it off again if it still fits.");
        }
        Some(note)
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
        if let Some(prompt) = self
            .sidechat_harness_prompt(chat_id, typed)
            .or_else(|| self.compare_harness_prompt(chat_id, typed))
        {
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
                let history = bounded_source_copy(&history, SIDECHAT_CONTEXT_BUDGET_CHARS, None);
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

    /// The output and diff of the `wanted` top-level tool calls as the run
    /// journal keeps them, by part id: newest first, until their outputs
    /// reach `enough` bytes.
    fn journaled_tools(
        &self,
        chat_id: &str,
        mut wanted: HashSet<&str>,
        enough: usize,
    ) -> crate::advisor::JournaledTools {
        let mut tools = crate::advisor::JournaledTools::new();
        let events = match self.journal.events_rev(chat_id) {
            Ok(events) => events,
            Err(err) => {
                tracing::warn!(chat = %chat_id, error = %err, "journal scan for tool outputs failed");
                return tools;
            }
        };
        let mut gathered = 0;
        for event in events {
            if wanted.is_empty() || gathered >= enough {
                break;
            }
            match event {
                Ok((_, AgentEvent::ToolResult { id, output, diff, .. })) => {
                    if wanted.remove(id.as_str()) {
                        gathered += output.as_ref().map_or(0, |o| o.len().min(COMPARE_TOOL_OUTPUT_CAP));
                        tools.insert(id, (output, diff));
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(chat = %chat_id, error = %err, "journal scan for tool outputs failed");
                    break;
                }
            }
        }
        tools
    }

    /// A Compare child's turns until it first answers: the source chat's
    /// conversation before the request, its tool calls included, as reference
    /// ahead of the request.
    fn compare_harness_prompt(&self, chat_id: &str, typed: &str) -> Option<String> {
        let delegation = self.workspace()?.chat(chat_id).ok().flatten()?.delegation?;
        let compare = delegation.compare?;
        let host = self.doc_host()?;
        if host
            .open(chat_id)
            .ok()?
            .doc()
            .completed_assistant_index(None)
            .is_some()
        {
            return None;
        }
        let entries = host
            .open(&delegation.delegated_by_chat_id)
            .ok()?
            .doc()
            .read_entries()
            .ok()?;
        let asked = zeron_proto::compare::prompt_entry_id(&compare.id);
        let before = entries
            .iter()
            .position(|entry| entry.id == asked)
            .unwrap_or(entries.len());
        let before = &entries[..before];
        let tools = self.journaled_tools(
            &delegation.delegated_by_chat_id,
            crate::advisor::tool_ids(before),
            COMPARE_TOOLS_BUDGET_CHARS,
        );
        Some(compare_prompt(
            typed,
            &bounded_source_copy(before, SIDECHAT_CONTEXT_BUDGET_CHARS, Some(&tools)),
        ))
    }

    /// What a sidechat's harness receives in place of the typed text: the
    /// boundary instruction, the source transcript on the first turn, and the
    /// typed message. `None` for an ordinary chat, which is every chat whose
    /// row names no source.
    fn sidechat_harness_prompt(&self, chat_id: &str, typed: &str) -> Option<String> {
        let chat = self.workspace()?.chat(chat_id).ok().flatten()?;
        let source_id = chat
            .relation()
            .filter(|relation| relation.started_with == zeron_proto::threads::StartedWith::Context)?
            .from
            .to_owned();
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
                .map(|entries| bounded_source_copy(&entries, SIDECHAT_CONTEXT_BUDGET_CHARS, None));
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
        if matches!(event, AgentEvent::Done { .. }) {
            self.journal.clear_user_stop(chat_id);
        }
        let problem = match event {
            AgentEvent::Error { message } => Some(message.as_str()),
            AgentEvent::Done { error: Some(error), .. } => Some(error.as_str()),
            _ => None,
        };
        if let (Some(message), Some(plugins)) = (problem, self.plugins.get()) {
            plugins.agents().observe_problem(chat_id, message);
        }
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

    fn awaiting_input(&self, chat_id: &str) -> bool {
        lock(&self.statuses)
            .get(chat_id)
            .is_some_and(|session| session.status == SessionStatus::AwaitingInput)
    }

    fn view_state(&self, chat_id: &str) -> (bool, Option<tokio::time::Instant>) {
        let state = self.viewers.state(chat_id);
        (state.count > 0, state.left_at)
    }

    fn touch_session(&self, chat_id: &str) {
        let _ = self.touch_sessions_and_next_in([chat_id]);
    }

    fn touch_sessions_and_next_in<'a>(
        &self,
        chat_ids: impl IntoIterator<Item = &'a str>,
    ) -> Option<std::time::Duration> {
        self.touch_sessions_at(chat_ids, Utc::now())
    }

    /// Notes in `statuses` that the callers' chats are alive at `now`, and
    /// publishes once one was last shown a heartbeat ago. The projection then
    /// takes along the chats noted since ([`activity`]).
    fn touch_sessions_at<'a>(
        &self,
        chat_ids: impl IntoIterator<Item = &'a str>,
        now: chrono::DateTime<Utc>,
    ) -> Option<std::time::Duration> {
        const BEAT: i64 = zeron_proto::view::SESSION_HEARTBEAT_MS;
        let asked: Vec<(&str, bool, i64)> = {
            let shown = self.activity_tx.get().unwrap_or(&self.sessions_tx).borrow();
            chat_ids
                .into_iter()
                .map(|chat_id| {
                    let row = shown
                        .binary_search_by(|row| row.chat_id.as_str().cmp(chat_id))
                        .ok()
                        .map(|at| &shown[at])
                        .filter(|row| zeron_proto::view::session_expires(row));
                    let due = row.is_some_and(|row| touch_due(row, now));
                    let next = row.filter(|_| !due).map_or(BEAT, |row| {
                        let age = now.signed_duration_since(row.updated_at).num_milliseconds();
                        BEAT - age.max(0)
                    });
                    (chat_id, due, next)
                })
                .collect()
        };
        let mut beat = false;
        let mut next_ms: Option<i64> = None;
        let mut statuses = lock(&self.statuses);
        for (chat_id, due, next) in asked {
            let Some(entry) = statuses.get_mut(chat_id) else {
                continue;
            };
            if !zeron_proto::view::session_expires(entry) {
                continue;
            }
            entry.updated_at = now;
            beat |= due;
            next_ms = Some(next_ms.map_or(next, |ms| ms.min(next)));
        }
        if beat {
            let mut list: Vec<Session> = statuses.values().cloned().collect();
            list.sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
            self.sessions_tx.send_replace(list.clone());
            drop(statuses);
            if self.activity_tx.get().is_none()
                && let Some(ws) = self.workspace()
            {
                list.retain(zeron_proto::view::session_expires);
                ws.touch_sessions(&list);
            }
        }
        next_ms.map(|ms| std::time::Duration::from_millis(ms as u64))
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
            .is_some_and(|h| !lock(&h.routed_steers).entries.is_empty())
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
        let delegated = self.delegated_waits(chat_id);
        let resumes = {
            let mut resuming = lock(&self.resuming);
            if status == SessionStatus::Working {
                resuming.remove(chat_id);
            }
            resuming.contains(chat_id)
        };
        let (mut completed_turn, mut outcome) = (completed_turn, outcome);
        // A Tandem hand-off is the same work going on, so its turn's end is held like a parked parent's.
        if status == SessionStatus::Idle && (delegated.is_some() || self.tandem.holds(chat_id)) {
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
            self.sessions_tx.send_replace(list);
            (session, was)
        };
        let (session, was) = session;
        if self.activity_tx.get().is_none()
            && let Some(ws) = self.workspace()
        {
            ws.record_session(&session);
        }
        if status != was
            && matches!(status, SessionStatus::AwaitingInput | SessionStatus::Errored)
            && let Some(ws) = self.workspace()
            && let Err(error) = ws.wake_chat(chat_id, now)
        {
            tracing::warn!(chat = %chat_id, %error, "couldn't wake a sleeping chat");
        }
        if (status != was || !known)
            && let Some(host) = self.doc_host()
        {
            if status == SessionStatus::Working {
                host.sync_for_turn(chat_id);
            } else {
                host.kick_sync();
            }
        }
    }

    fn set_runtime_wait(&self, chat_id: &str, waiting: Option<zeron_proto::SessionWaiting>) {
        let mut waits = lock(&self.runtime_waits);
        match waiting {
            Some(waiting) => waits.insert(chat_id.to_owned(), waiting),
            None => waits.remove(chat_id),
        };
    }

    fn set_waiting(&self, chat_id: &str, waiting: Option<zeron_proto::SessionWaiting>) {
        self.set_runtime_wait(chat_id, waiting);
        self.publish_waiting(chat_id);
    }

    fn delegated_waits(&self, chat_id: &str) -> Option<Vec<zeron_proto::WaitingOn>> {
        self.delegations.get()?.waiting_on(chat_id, self.stopped_at(chat_id))
    }

    /// When a Stop ended the turn this chat rests on, if one did.
    fn stopped_at(&self, chat_id: &str) -> Option<chrono::DateTime<Utc>> {
        if let Some(end) = lock(&self.held_ends).get(chat_id) {
            return (end.outcome == Some(DoneStatus::Interrupted)).then_some(end.since);
        }
        lock(&self.statuses)
            .get(chat_id)
            .filter(|row| !is_active(row))?
            .last_turn_outcome
            .filter(|o| o.status == DoneStatus::Interrupted && !o.resumes)
            .map(|o| o.finished_at)
    }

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

    fn refresh_delegated(&self, chat_id: &str) {
        let delegated = self.delegated_waits(chat_id);
        let row = lock(&self.statuses).get(chat_id).map(|s| (s.status, s.waiting.is_some()));
        match (row, delegated) {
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
            (Some((SessionStatus::Idle, _)), None) if lock(&self.held_ends).contains_key(chat_id) => {
                self.set_status(chat_id, SessionStatus::Idle, false);
            }
            (Some((SessionStatus::Idle, _)), _) => self.publish_waiting(chat_id),
            _ => {}
        }
    }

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

    fn continues_with_sent_message(&self, chat_id: &str) -> bool {
        self.doc_host()
            .and_then(|host| host.open(chat_id).ok())
            .is_some_and(|handle| handle.continues_with_sent_message())
    }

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
            _ => zeron_mcp::Delegation::Parent,
        }
    }

    async fn ipc_port_ready(&self, limit: std::time::Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let rung = self.ipc_ready.notified();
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

    pub(super) fn external_server_names(&self) -> Vec<String> {
        self.mcp_servers
            .get()
            .map(|m| m.external_pool().ready_server_names())
            .unwrap_or_default()
    }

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

    pub(super) async fn refresh_mcp_servers_for_run(&self) {
        if let Some(mcp_servers) = self.mcp_servers.get() {
            mcp_servers.refresh_for_run().await;
        }
    }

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
            return (cwd_ok_row && owner.is_none_or(|owner| owner == harness))
                .then_some(stored.session_id);
        }
        let (session_id, session_cwd, owner) = self.journal_harness_session(chat_id)?;
        if let Some(owner) = owner {
            self.cache_harness_session(chat_id, &session_id, &session_cwd, owner);
        }
        (cwd_ok(&session_cwd) && owner.is_none_or(|owner| owner == harness)).then_some(session_id)
    }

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

    fn own_provider_session(doc: &SessionDoc, harness: HarnessId, cwd: &str) -> Option<String> {
        if !doc.provider_switched() {
            return None;
        }
        doc.provider_session(harness.as_str())
            .filter(|mark| !mark.session_id.is_empty() && session_cwd_matches(&mark.cwd, cwd))
            .map(|mark| mark.session_id)
    }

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
        if let Some(at) = lock(&self.forked_at).get(chat_id) {
            return at.clone();
        }
        let at = self.journaled_fork_instant(chat_id).ok()?;
        lock(&self.forked_at)
            .entry(chat_id.to_string())
            .or_insert(at)
            .clone()
    }

    /// A fork's journal opens with the instant it was made, unless a message ran before the fork
    /// was finished: then only the whole journal tells, and only a possible fork's is searched.
    fn journaled_fork_instant(
        &self,
        chat_id: &str,
    ) -> Result<Option<String>, crate::run_journal::JournalError> {
        let opening = self
            .journal
            .events(chat_id)?
            .find_map(|item| match item {
                Ok((_, AgentEvent::BranchPending { forked_at, .. })) => {
                    forked_at.map(|at| Ok(Some(at)))
                }
                Ok((_, AgentEvent::SessionStarted { .. })) => Some(Ok(None)),
                Ok(_) => None,
                Err(err) => Some(Err(err)),
            })
            .transpose()?
            .flatten();
        let row = self
            .workspace()
            .and_then(|workspace| workspace.chat(chat_id).ok()?);
        if opening.is_some() || row.is_some_and(|chat| chat.forked_from_chat_id.is_none()) {
            return Ok(opening);
        }
        self.journal
            .events_rev_with(chat_id, &["forkedAt"])?
            .find_map(|item| match item {
                Ok((_, AgentEvent::BranchPending { forked_at, .. })) => forked_at.map(Ok),
                Ok(_) => None,
                Err(err) => Some(Err(err)),
            })
            .transpose()
    }

    /// The branch the chat's next run must apply: the live map, else the
    /// journal (a `BranchPending` newer than the last `SessionStarted`).
    fn pending_branch(&self, chat_id: &str) -> Option<SessionBranch> {
        if let Some(branch) = lock(&self.pending_branches).get(chat_id) {
            return branch.clone();
        }
        let pending = self
            .journal
            .events_rev_with(chat_id, &["branchPending", "sessionStarted"])
            .ok()?
            .find_map(|item| match item {
                Ok((_, AgentEvent::BranchPending { keep, drop, .. })) => {
                    Some(Ok(Some(SessionBranch { keep, drop })))
                }
                Ok((_, AgentEvent::SessionStarted { .. })) => Some(Ok(None)),
                Ok(_) => None,
                Err(err) => Some(Err(err)),
            })
            .transpose()
            .ok()?
            .flatten();
        lock(&self.pending_branches)
            .entry(chat_id.to_string())
            .or_insert(pending)
            .clone()
    }

    fn set_pending_branch(&self, chat_id: &str, branch: SessionBranch, forked_at: Option<String>) {
        self.tandem.untell(chat_id);
        self.tandem.reread(chat_id);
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
        self.tandem.untell(chat_id);
        self.tandem.reread(chat_id);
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
                continue;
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

    fn resume_was_rejected(&self, chat_id: &str, session_id: &str) -> bool {
        lock(&self.rejected_resumes)
            .get(chat_id)
            .is_some_and(|ids| ids.contains(session_id))
    }

    fn reject_resume(
        &self,
        chat_id: &str,
        session_id: Option<&str>,
        harness: HarnessId,
        cwd: &str,
    ) {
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

    fn reviving(&self, chat_id: &str, message_id: &str) -> bool {
        lock(&self.revivals)
            .get(chat_id)
            .is_some_and(|revival| revival.message_id == message_id)
    }

    fn user_stop_count(&self, chat_id: &str) -> u64 {
        lock(&self.user_stops).get(chat_id).copied().unwrap_or(0)
    }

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
            if runs.get(chat_id).is_some_and(|h| h.run_id == run_id)
                && let Some(h) = runs.remove(chat_id)
            {
                lock(&h.routed_steers).closed = true;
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
    above: usize,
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
    doc.insert_message_before_last(above, &SessionMessageEntry {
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

#[derive(Clone, Copy)]
enum ProviderSession<'a> {
    Fresh,
    Continued(Option<&'a str>),
}

fn note_fork_history_session(doc: &SessionDoc, carried: bool, session_id: &str) {
    if carried && !session_id.is_empty() {
        let _ = doc.set_fork_history_session(session_id);
    }
}

fn session_cwd_matches(session_cwd: &str, cwd: &str) -> bool {
    session_cwd.is_empty()
        || session_cwd == cwd
        || std::fs::canonicalize(session_cwd)
            .is_ok_and(|a| std::fs::canonicalize(cwd).is_ok_and(|b| a == b))
}

const HISTORY_REPLAY_CHARS: usize = 80_000;
const HISTORY_MESSAGE_CHARS: usize = 8_000;
const HISTORY_TOOL_OUTPUT_CHARS: usize = 600;

/// The CLI shows the agent only the first 2K of a hook's output over 10,000 characters.
const CLAUDE_LEDGER_CHARS: usize = 9_000;
const LEDGER_CHARS: usize = 18_000;
const LEDGER_FILES: usize = 20;

fn person_messages(entries: &[SessionMessageEntry], budget: usize) -> Vec<String> {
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
        if used + line.len() > budget {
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

/// The newest `LEDGER_FILES` of `items`, which holds the last of `total`.
fn listed(items: &[String], total: usize) -> String {
    let shown = &items[items.len().saturating_sub(LEDGER_FILES)..];
    match total - shown.len() {
        0 => shown.join(", "),
        more => format!("{} (and {more} more)", shown.join(", ")),
    }
}

fn uncommitted_files(dir: &str) -> Vec<String> {
    let mut git = std::process::Command::new("git");
    // No index write, or diff-sync's watch would loop on this probe.
    git.args(["--no-optional-locks", "status", "--porcelain"])
        .current_dir(dir)
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x08000000);
    }
    let Ok(out) = git.output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.get(3..))
        .map(str::to_string)
        .collect()
}

/// The files the agent edited and read and the last commands it ran, from the doc's tool calls.
fn work_trail(entries: &[SessionMessageEntry], dir: Option<&str>) -> Vec<String> {
    let short = |path: &str| {
        dir.and_then(|dir| path.strip_prefix(dir))
            .map(|rest| rest.trim_start_matches(['/', '\\']))
            .filter(|rest| !rest.is_empty())
            .unwrap_or(path)
            .to_string()
    };
    let latest = |list: &mut Vec<String>, path: String| {
        list.retain(|seen| *seen != path);
        list.push(path);
    };
    let (mut edited, mut read, mut commands) = (Vec::new(), Vec::new(), Vec::new());
    for part in entries.iter().flat_map(|entry| &entry.parts) {
        let MessagePart::Tool {
            call, exit_code, ..
        } = part
        else {
            continue;
        };
        match call {
            ToolCall::WriteFile { path, .. }
            | ToolCall::EditFile { path, .. }
            | ToolCall::ApplyPatch { path: Some(path) } => latest(&mut edited, short(path)),
            ToolCall::ReadFile { path } => latest(&mut read, short(path)),
            ToolCall::Exec { command } => commands.push((command, exit_code)),
            _ => {}
        }
    }
    read.retain(|path| !edited.contains(path));
    let mut lines = Vec::new();
    if !edited.is_empty() {
        lines.push(format!(
            "- Files edited in this chat, most recent last: {}",
            listed(&edited, edited.len())
        ));
    }
    if !read.is_empty() {
        lines.push(format!(
            "- Files read and not edited, most recent last: {}",
            listed(&read, read.len())
        ));
    }
    if !commands.is_empty() {
        let last: Vec<String> = commands[commands.len().saturating_sub(3)..]
            .iter()
            .map(|(command, exit_code)| {
                let command = clip_chars(&zeron_proto::view::single_line(command), 200);
                match exit_code {
                    Some(code) => format!("  - {command} (exit {code})"),
                    None => format!("  - {command}"),
                }
            })
            .collect();
        lines.push(format!(
            "- Last commands run, oldest first:\n{}",
            last.join("\n")
        ));
    }
    lines
}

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

fn legacy_mcp_migration_notice(mode: ZeronToolsMode) -> Option<&'static str> {
    match mode {
        ZeronToolsMode::CliOnly => Some(
            "This chat previously used the legacy `zeron` MCP server (`mcp__zeron__*` tools), which has been replaced by the `zeron` CLI — it has not disconnected. Do not say `zeron` MCP disconnected; use `zeron tool list`, `zeron tool schema <name>`, `zeron tool call <name> --stdin`, and `zeron mcp call <server> <tool> --stdin` in your shell instead.",
        ),
        ZeronToolsMode::CompactBridge => Some(
            "This chat previously used the legacy `zeron` MCP tools (`mcp__zeron__*`), which have been replaced by `zeron_discover` and `zeron_call` — the server has not disconnected. Use `zeron_discover` and `zeron_call` instead.",
        ),
        ZeronToolsMode::LegacyMcp | ZeronToolsMode::None => None,
    }
}

fn history_used_legacy_zeron_mcp(
    entries: &[zeron_doc::SessionMessageEntry],
    journal: Option<(&RunJournal, &str)>,
) -> bool {
    let mut saw_legacy_mcp = false;
    for entry in entries.iter().rev() {
        for part in entry.parts.iter().rev() {
            let zeron_doc::MessagePart::Tool {
                id,
                call,
                execution_key,
                ..
            } = part
            else {
                continue;
            };
            match call {
                zeron_proto::ToolCall::Exec { command }
                    if zeron_proto::delegation::contains_zeron_cli_invocation(command) =>
                {
                    return false;
                }
                zeron_proto::ToolCall::Mcp { server, tool, .. }
                    if server.eq_ignore_ascii_case("zeron") =>
                {
                    if matches!(tool.as_str(), "zeron_discover" | "zeron_call") {
                        continue;
                    }
                    if let (Some((journal, chat_id)), Some(exec_key)) =
                        (journal, execution_key.as_deref())
                        && let Ok(Some(exchange)) =
                            journal.tool_exchange_for_key(chat_id, id, exec_key)
                    {
                        match &exchange.call {
                            zeron_proto::ToolCall::Exec { command }
                                if zeron_proto::delegation::contains_zeron_cli_invocation(
                                    command,
                                ) =>
                            {
                                return false;
                            }
                            zeron_proto::ToolCall::Mcp { .. } => {
                                saw_legacy_mcp = true;
                                continue;
                            }
                            _ => {}
                        }
                    }
                    saw_legacy_mcp = true;
                }
                zeron_proto::ToolCall::Unknown { name, .. }
                    if ["mcp__zeron__", "zeron__", "zeron.", "zeron/"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix)) =>
                {
                    saw_legacy_mcp = true;
                }
                _ => {}
            }
        }
    }
    saw_legacy_mcp
}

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
                        let suppress = *privacy_suppressed;
                        let sanitized = sanitize_tool_call(call);
                        let suppress_output = suppress
                            || zeron_proto::delegation::is_delegating_command(call)
                            || !matches!(sanitized, zeron_proto::ToolCall::Exec { .. });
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pickup {
    Resume,
    AwaitingAnswer,
    Exhausted,
    Skip,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TurnTail {
    reached_provider: bool,
    awaiting_input: bool,
    finished: bool,
}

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

const CUT_BY_RESTART: &str = "Zeron restarted";
const CUT_BY_LIMIT: &str = "the account it ran on hit its usage limit; you are on another one now";

fn revival_prompt(original: &str, cause: &str) -> String {
    format!(
        "Your previous turn was cut off before it finished ({cause}). Continue \
         where you left off. Anything you already completed, such as edits, commands or \
         commits, is done: check before repeating it. The request is below for \
         reference; if it is not in your history yet, handle it now.\n\n\
         <request>\n{original}\n</request>"
    )
}

const SHUTDOWN_NOTE: &str = "Run interrupted by engine shutdown";

const FRESH_START_NOTICE: &str = "The provider no longer has this chat's earlier session, \
                                  so this reply starts a new one";

const SPAWN_RETRY_DELAYS: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(250),
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(3),
];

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
        _ => cfg!(windows) && matches!(err.raw_os_error(), Some(32 | 33)),
    }
}

const CLI_REPLACED_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

fn cli_replaced_recently(harness: &dyn Harness) -> bool {
    harness
        .executable_path()
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < CLI_REPLACED_WINDOW)
}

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

const HEARTBEAT_CHECK: std::time::Duration = std::time::Duration::from_secs(5);

fn touch_due(session: &Session, now: chrono::DateTime<Utc>) -> bool {
    zeron_proto::view::session_expires(session)
        && now.signed_duration_since(session.updated_at).num_milliseconds()
            >= zeron_proto::view::SESSION_HEARTBEAT_MS
}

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

fn next_commit(last: Option<tokio::time::Instant>) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    match last {
        Some(at) => (at + std::time::Duration::from_millis(STREAM_COMMIT_MS)).max(now),
        None => now,
    }
}

#[cfg(test)]
thread_local! {
    static FLUSH_TICKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct WithheldSegment {
    entry_index: usize,
    written: Written,
    folded: Vec<MessagePart>,
}

struct PriorOpenSegment {
    entry_index: usize,
    written: Written,
    folded: Vec<MessagePart>,
    withhold_unresolved_execs: bool,
}

#[derive(Default)]
struct PriorOpenSegments {
    next_id: usize,
    segments: HashMap<usize, PriorOpenSegment>,
    tools: HashMap<String, usize>,
}

impl PriorOpenSegments {
    fn register(&mut self, open_tools: Vec<String>, seg: PriorOpenSegment) {
        if open_tools.is_empty() {
            return;
        }
        let seg_id = self.next_id;
        self.next_id += 1;
        for tool_id in open_tools {
            if let Some(old_seg_id) = self.tools.insert(tool_id, seg_id)
                && old_seg_id != seg_id
            {
                self.release_if_unreferenced(old_seg_id);
            }
        }
        self.segments.insert(seg_id, seg);
    }

    fn contains_tool(&self, tool_id: &str) -> bool {
        self.tools.contains_key(tool_id)
    }

    fn segment_for_tool_mut(&mut self, tool_id: &str) -> Option<&mut PriorOpenSegment> {
        let seg_id = *self.tools.get(tool_id)?;
        self.segments.get_mut(&seg_id)
    }

    fn finish_tool(&mut self, tool_id: &str) {
        if let Some(seg_id) = self.tools.remove(tool_id) {
            self.release_if_unreferenced(seg_id);
        }
    }

    fn release_if_unreferenced(&mut self, seg_id: usize) {
        if !self.tools.values().any(|&id| id == seg_id) {
            self.segments.remove(&seg_id);
        }
    }

    fn clear(&mut self) {
        self.tools.clear();
        self.segments.clear();
    }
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

struct SubagentSink {
    doc_id: String,
    doc: crate::doc_host::DocWriter,
    entry_id: String,
    started_at: i64,
    entry_index: Option<usize>,
    written: Written,
    folded: Vec<MessagePart>,
    withheld_segments: Vec<WithheldSegment>,
    dirty: bool,
}

impl SubagentSink {
    fn flush(&mut self, device_id: &str) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if self.folded.is_empty() {
            return;
        }
        let result = match self.entry_index {
            Some(ix) => {
                let mut w = SegmentWriter::resume(&self.doc, ix, std::mem::take(&mut self.written));
                let r = w.sync_rendered(&self.folded, render_part);
                let (ix, written) = w.into_written();
                self.entry_index = Some(ix);
                self.written = written;
                r
            }
            None => {
                match SegmentWriter::begin(&self.doc, &self.entry_id, device_id, self.started_at) {
                    Ok(mut w) => {
                        let r = w.sync_rendered(&self.folded, render_part);
                        let (ix, written) = w.into_written();
                        self.entry_index = Some(ix);
                        self.written = written;
                        r
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(err) = result {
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
        let closed = self.close_segment(device_id, MessageStatus::Complete);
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
        self.written = Written::default();
        self.folded = Vec::new();
        self.dirty = false;
    }

    fn close_segment(
        &mut self,
        device_id: &str,
        status: MessageStatus,
    ) -> Result<Option<(usize, Written)>, DocError> {
        let mut writer = match self.entry_index.take() {
            Some(ix) => SegmentWriter::resume(&self.doc, ix, std::mem::take(&mut self.written)),
            None if self.folded.is_empty() => return Ok(None),
            None => SegmentWriter::begin(&self.doc, &self.entry_id, device_id, self.started_at)?,
        };
        writer.sync_rendered(&self.folded, render_part)?;
        writer.close(status).map(Some)
    }

    fn has_unresolved_execs(&self) -> bool {
        if !self.withheld_segments.is_empty() || parts_have_unresolved_execs(&self.folded) {
            return true;
        }
        self.doc
            .read_entries()
            .map(|entries| entries.iter().any(|e| parts_have_unresolved_execs(&e.parts)))
            .unwrap_or(false)
    }

    fn flush_withheld_snapshot(&mut self, device_id: &str, status: MessageStatus) -> Option<String> {
        self.dirty = true;
        self.flush(device_id);
        let mut entries = zeron_doc::join_continuation_entries(self.doc.read_entries().ok()?);
        for entry in &mut entries {
            entry.parts = render_parts_with_policy(&entry.parts, true);
        }
        if let Some(last) = entries.last_mut() {
            last.status = Some(status);
        }
        serde_json::to_string(&entries).ok()
    }

    fn finish(
        mut self,
        device_id: &str,
        status: MessageStatus,
        withhold_unresolved_execs: bool,
    ) -> Option<String> {
        if !withhold_unresolved_execs {
            for seg in self.withheld_segments.drain(..) {
                if let Err(err) = SegmentWriter::resume(&self.doc, seg.entry_index, seg.written)
                    .sync_rendered(&seg.folded, render_part)
                {
                    tracing::warn!(
                        doc = %self.doc_id,
                        error = %err,
                        "subagent withheld segment reveal failed"
                    );
                }
            }
        }
        if let Err(err) = self.close_segment(device_id, status) {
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

fn cap_review_text(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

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

#[derive(Debug, Clone)]
struct TrackedExecRef {
    doc_id: String,
    tool_id: String,
    execution_key: String,
}

#[derive(Debug, Clone)]
struct OpenExec {
    doc_id: String,
    tool_id: String,
    suppress_output: bool,
}

fn is_delegation_dispatch(d: &zeron_mcp::AuthenticatedToolDispatch) -> bool {
    d.server.eq_ignore_ascii_case("zeron")
        && zeron_proto::delegation::is_withheld_cli_tool_name(&d.tool)
}

#[derive(Debug, Default)]
struct DispatchObservation {
    mutated_current: bool,
    redact_committed: Vec<(String, String, bool)>,
}

#[derive(Default)]
struct ExecCliCorrelator {
    active_keys: HashMap<(String, String), String>,
    last_keys: HashMap<(String, String), String>,
    open_execs: HashMap<String, OpenExec>,
    turn_execs: Vec<TrackedExecRef>,
    suppressed_keys: std::collections::HashSet<String>,
}

fn suppress_tool_part(part: &mut MessagePart) -> bool {
    let MessagePart::Tool {
        output,
        diff,
        output_ref,
        output_bytes,
        diff_ref,
        diff_stats,
        preview_paths,
        exit_code,
        output_truncated,
        output_lines,
        privacy_suppressed,
        ..
    } = part
    else {
        return false;
    };
    let mut changed = false;
    if !*privacy_suppressed {
        *privacy_suppressed = true;
        changed = true;
    }
    if output.take().is_some() {
        changed = true;
    }
    if diff.take().is_some() {
        changed = true;
    }
    if output_ref.take().is_some() {
        changed = true;
    }
    if output_bytes.take().is_some() {
        changed = true;
    }
    if diff_ref.take().is_some() {
        changed = true;
    }
    if diff_stats.take().is_some() {
        changed = true;
    }
    if !preview_paths.is_empty() {
        preview_paths.clear();
        changed = true;
    }
    if exit_code.take().is_some() {
        changed = true;
    }
    if *output_truncated {
        *output_truncated = false;
        changed = true;
    }
    if output_lines.take().is_some() {
        changed = true;
    }
    changed
}

fn suppress_tool_result_event(event: &AgentEvent) -> AgentEvent {
    match event {
        AgentEvent::ToolResult { id, is_error, .. } => AgentEvent::ToolResult {
            id: id.clone(),
            is_error: *is_error,
            output: None,
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: None,
        },
        AgentEvent::Subagent {
            parent_tool_use_id,
            event: child,
        } => AgentEvent::Subagent {
            parent_tool_use_id: parent_tool_use_id.clone(),
            event: Box::new(suppress_tool_result_event(child)),
        },
        other => other.clone(),
    }
}

impl ExecCliCorrelator {
    fn for_grant(_grant_id: Option<u64>) -> Self {
        Self::default()
    }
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
            AgentEvent::ToolCall { id, call } if id != zeron_proto::LIVE_PLAN_TOOL_ID => {
                let pair = (scope_doc, id.clone());
                if let Some(existing) = self.active_keys.get(&pair) {
                    return Some(existing.clone());
                }
                if call.skill_path().is_some()
                    && let Some(last) = self.last_keys.get(&pair)
                {
                    return Some(last.clone());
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

    fn is_suppressed_key(&self, key: Option<&str>) -> bool {
        key.is_some_and(|k| self.suppressed_keys.contains(k))
    }

    fn redact_suppressed_parts(&self, _doc_id: &str, parts: &mut [MessagePart]) -> bool {
        if self.suppressed_keys.is_empty() {
            return false;
        }
        let mut changed = false;
        for part in parts.iter_mut() {
            if let MessagePart::Tool {
                execution_key: Some(key),
                ..
            } = part
                && self.suppressed_keys.contains(key)
                && suppress_tool_part(part)
            {
                changed = true;
            }
        }
        changed
    }

    fn mark_delegation_dispatches(&mut self, drained: &DrainedCliDispatches) {
        for obs in &drained.dispatches {
            if !is_delegation_dispatch(&obs.dispatch) {
                continue;
            }
            if let Some(key) = obs.dispatch.execution_key.as_deref() {
                self.suppressed_keys.insert(key.to_owned());
                if let Some(open) = self.open_execs.get_mut(key) {
                    open.suppress_output = true;
                }
            }
        }
    }

    fn redact_all_folded(
        &self,
        chat_id: &str,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
    ) -> DispatchObservation {
        let mut obs = DispatchObservation::default();
        if self.redact_suppressed_parts(chat_id, folded) {
            obs.mutated_current = true;
        }
        for (sub_doc_id, sub_parts, sub_dirty) in subagent_folds.iter_mut() {
            if self.redact_suppressed_parts(sub_doc_id, sub_parts) {
                **sub_dirty = true;
            }
        }
        obs
    }

    fn observe_dispatches(
        &mut self,
        drained: DrainedCliDispatches,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        _journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        self.mark_delegation_dispatches(&drained);
        self.redact_all_folded(chat_id, folded, subagent_folds)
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
        _journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        self.mark_delegation_dispatches(&dispatches);
        let suppress_output = self.suppressed_keys.contains(execution_key)
            || zeron_proto::delegation::is_delegating_command(&zeron_proto::ToolCall::Exec {
                command: command.to_owned(),
            });
        if suppress_output {
            self.suppressed_keys.insert(execution_key.to_owned());
        }
        self.open_execs.insert(
            execution_key.to_owned(),
            OpenExec {
                doc_id: doc_id.to_owned(),
                tool_id: id.to_owned(),
                suppress_output,
            },
        );
        self.record_turn_exec(TrackedExecRef {
            doc_id: doc_id.to_owned(),
            tool_id: id.to_owned(),
            execution_key: execution_key.to_owned(),
        });
        self.redact_all_folded(chat_id, folded, subagent_folds)
    }

    #[allow(clippy::too_many_arguments)]
    fn on_exec_close(
        &mut self,
        _doc_id: &str,
        _id: &str,
        execution_key: &str,
        _cli_grant_active: bool,
        dispatches: DrainedCliDispatches,
        folded: &mut [MessagePart],
        subagent_folds: &mut [(&str, &mut Vec<MessagePart>, &mut bool)],
        journal: &RunJournal,
        chat_id: &str,
    ) -> DispatchObservation {
        self.mark_delegation_dispatches(&dispatches);
        let Some(open) = self.open_execs.remove(execution_key) else {
            return self.redact_all_folded(chat_id, folded, subagent_folds);
        };
        let suppressed = open.suppress_output || self.suppressed_keys.contains(execution_key);
        if suppressed {
            self.suppressed_keys.insert(execution_key.to_owned());
        }
        let decision = if suppressed {
            crate::run_journal::ToolOutputDecision::Suppressed
        } else {
            crate::run_journal::ToolOutputDecision::Allowed
        };
        let _ = journal.record_tool_output_decision(chat_id, execution_key, decision);
        self.redact_all_folded(chat_id, folded, subagent_folds)
    }

    fn commit_closed_parent_exec(&mut self, doc_id: &str, execution_key: &str) {
        self.turn_execs
            .retain(|tracked| !(tracked.doc_id == doc_id && tracked.execution_key == execution_key));
    }

    #[allow(clippy::too_many_arguments)]
    fn on_subagent_event(
        &mut self,
        sub_doc_id: &str,
        sub_event: &AgentEvent,
        execution_key: Option<&str>,
        _cli_grant_active: bool,
        _sub_folded: &mut [MessagePart],
        journal: &RunJournal,
        chat_id: &str,
    ) -> bool {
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
                let suppress_output = self.suppressed_keys.contains(exec_key)
                    || zeron_proto::delegation::is_delegating_command(call);
                if suppress_output {
                    self.suppressed_keys.insert(exec_key.to_owned());
                }
                self.open_execs.insert(
                    exec_key.to_owned(),
                    OpenExec {
                        doc_id: sub_doc_id.to_owned(),
                        tool_id: id.clone(),
                        suppress_output,
                    },
                );
                self.record_turn_exec(TrackedExecRef {
                    doc_id: sub_doc_id.to_owned(),
                    tool_id: id.clone(),
                    execution_key: exec_key.to_owned(),
                });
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
                let suppressed = matches!(self.open_execs.remove(&exec_key), Some(open) if open.suppress_output)
                    || self.suppressed_keys.contains(&exec_key);
                if suppressed {
                    self.suppressed_keys.insert(exec_key.clone());
                }
                let decision = if suppressed {
                    crate::run_journal::ToolOutputDecision::Suppressed
                } else {
                    crate::run_journal::ToolOutputDecision::Allowed
                };
                let _ = journal.record_tool_output_decision(chat_id, &exec_key, decision);
                return self.redact_suppressed_parts(sub_doc_id, _sub_folded);
            }
            _ => {}
        }
        false
    }

    fn finalize_turn(&mut self, journal: &RunJournal, chat_id: &str, grant_still_active: bool) {
        let empty = HashMap::new();
        self.finalize_turn_keeping_open(journal, chat_id, grant_still_active, &empty);
    }

    fn finalize_turn_keeping_open(
        &mut self,
        journal: &RunJournal,
        chat_id: &str,
        grant_still_active: bool,
        keep_parent_tools: &HashMap<String, usize>,
    ) {
        if !grant_still_active && keep_parent_tools.is_empty() {
            self.finalize_run(journal, chat_id);
            return;
        }
        self.open_execs.retain(|_, open| {
            open.doc_id != chat_id || keep_parent_tools.contains_key(&open.tool_id)
        });
        self.turn_execs
            .retain(|tracked| self.open_execs.contains_key(&tracked.execution_key));
    }

    fn finalize_run(&mut self, _journal: &RunJournal, _chat_id: &str) {
        self.open_execs.clear();
        self.turn_execs.clear();
    }
}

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

fn redact_carried_over_live_event(
    event: &AgentEvent,
    seg_folded: &[MessagePart],
    tool_id: &str,
    _withhold_unresolved_execs: bool,
    correlator: &ExecCliCorrelator,
    event_exec_key: Option<&str>,
) -> AgentEvent {
    let matched = event_exec_key
        .and_then(|key| {
            seg_folded.iter().rev().find_map(|part| match part {
                MessagePart::Tool {
                    id,
                    call,
                    privacy_suppressed,
                    execution_key,
                    ..
                } if id == tool_id && execution_key.as_deref() == Some(key) => {
                    Some((call, *privacy_suppressed))
                }
                _ => None,
            })
        })
        .or_else(|| {
            seg_folded.iter().rev().find_map(|part| match part {
                MessagePart::Tool {
                    id,
                    call,
                    privacy_suppressed,
                    ..
                } if id == tool_id => Some((call, *privacy_suppressed)),
                _ => None,
            })
        });
    let suppressed = correlator.is_suppressed_key(event_exec_key)
        || matched.is_some_and(|(call, privacy_suppressed)| {
            privacy_suppressed || zeron_proto::delegation::is_delegating_command(call)
        });
    if suppressed {
        return suppress_tool_result_event(event);
    }
    if let (
        AgentEvent::ToolResult {
            id,
            is_error,
            output,
            diff,
            preview_paths,
            image_payloads,
            exit_code,
        },
        Some((zeron_proto::ToolCall::Exec { command }, _)),
    ) = (event, matched)
    {
        return AgentEvent::ToolResult {
            id: id.clone(),
            is_error: *is_error,
            output: output
                .as_deref()
                .and_then(|raw| zeron_doc::redact_exec_output(command, raw)),
            diff: diff.clone(),
            preview_paths: preview_paths.clone(),
            image_payloads: image_payloads.clone(),
            exit_code: *exit_code,
        };
    }
    event.clone()
}

fn render_parts_with_policy(
    parts: &[MessagePart],
    _withhold_unresolved_execs: bool,
) -> Vec<MessagePart> {
    parts.iter().map(render_part).collect()
}

fn render_part(part: &MessagePart) -> MessagePart {
    match part {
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
            called_at_ms,
            script,
        } => {
            let suppress = *privacy_suppressed;
            let sanitized = sanitize_tool_call(call);
            let is_display_error = *is_error
                && matches!(
                    &sanitized,
                    zeron_proto::ToolCall::Mcp { server, tool, .. }
                        if server == "zeron" && matches!(tool.as_str(), "show_visual" | "show_image")
                );
            let suppress_exec_tail = suppress
                || zeron_proto::delegation::is_delegating_command(call)
                || (!matches!(sanitized, zeron_proto::ToolCall::Exec { .. })
                    && !is_display_error
                    && !zeron_proto::delegation::is_zeron_advisor(&sanitized));
            MessagePart::Tool {
                id: id.clone(),
                call: sanitized,
                is_error: *is_error,
                resolved: *resolved,
                output: if suppress_exec_tail {
                    None
                } else {
                    output.clone()
                },
                diff: if suppress { None } else { diff.clone() },
                output_ref: if suppress { None } else { output_ref.clone() },
                output_bytes: if suppress_exec_tail {
                    None
                } else {
                    *output_bytes
                },
                diff_ref: if suppress { None } else { diff_ref.clone() },
                diff_stats: if suppress { None } else { diff_stats.clone() },
                subagent_ref: subagent_ref.clone(),
                subagent_status: *subagent_status,
                subagent_tail: subagent_tail.clone(),
                html_render: html_render.clone(),
                delegate_route: delegate_route.clone(),
                preview_paths: if suppress {
                    Vec::new()
                } else {
                    preview_paths.clone()
                },
                exit_code: if suppress_exec_tail { None } else { *exit_code },
                output_truncated: if suppress_exec_tail {
                    false
                } else {
                    *output_truncated
                },
                output_lines: if suppress_exec_tail {
                    None
                } else {
                    *output_lines
                },
                review: review.as_ref().map(|r| zeron_proto::ToolReview {
                    risk: r.risk.as_deref().map(|risk| cap_review_text(risk, 32)),
                    reason: r.reason.as_deref().map(|why| cap_review_text(why, 600)),
                    ..r.clone()
                }),
                chats: chats.clone(),
                privacy_suppressed: suppress,
                execution_key: execution_key.clone(),
                called_at_ms: *called_at_ms,
                script: script.as_ref().map(|s| zeron_proto::ToolScript {
                    label: s.label.as_deref().map(|label| {
                        cap_review_text(&zeron_proto::redact::redact_command_output(label), 200)
                    }),
                    ..s.clone()
                }),
            }
        }
        other => other.clone(),
    }
}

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
) -> Result<(), DocError> {
    if folded.is_empty() {
        return Ok(());
    }
    if writer.is_none() {
        *writer = Some(SegmentWriter::begin(doc, entry_id, device_id, started_at)?);
    }
    if let Some(w) = writer.as_mut() {
        w.sync_rendered(folded, render_part)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn finish_segment_returning_state<'a>(
    doc: &'a SessionDoc,
    mut writer: Option<SegmentWriter<'a>>,
    entry_id: &str,
    device_id: &str,
    started_at: i64,
    folded: &[MessagePart],
    status: MessageStatus,
    withhold_unresolved_execs: bool,
) -> Result<(Option<(usize, Written)>, Option<WithheldSegment>), DocError> {
    sync_segment(doc, &mut writer, entry_id, device_id, started_at, folded)?;
    let state = writer.map(|w| w.close(status)).transpose()?;
    let withheld = if withhold_unresolved_execs
        && parts_have_unresolved_execs(folded)
        && let Some((entry_index, written)) = state.as_ref()
    {
        Some(WithheldSegment {
            entry_index: *entry_index,
            written: written.clone(),
            folded: folded.to_vec(),
        })
    } else {
        None
    };
    Ok((state, withheld))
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
    Ok(finish_segment_returning_state(
        doc,
        writer,
        entry_id,
        device_id,
        started_at,
        folded,
        status,
        withhold_unresolved_execs,
    )?
    .1)
}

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
    revival: Option<Revival>,
    stops_seen: u64,
    fork_history_sent: Arc<std::sync::atomic::AtomicBool>,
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
    let prompt = zeron_proto::invocation::harness_prompt(prompt, HarnessId::Cursor);
    let entries = doc.read_entries()?;
    let preceding: Vec<_> = entries
        .iter()
        .take_while(|entry| entry.id != current_id)
        .collect();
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwaitRefused {
    NoRun,
    NoWake,
}

struct ParkedWait {
    since: chrono::DateTime<Utc>,
    completed_turn: Option<String>,
    outcome: Option<DoneStatus>,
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

async fn next_wake(
    rx: &mut tokio::sync::watch::Receiver<u64>,
    seen: u64,
) -> Result<(), tokio::sync::watch::error::RecvError> {
    rx.wait_for(|&seq| seq > seen).await.map(|_| ())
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
    let mut _mcp_grant = None;
    let mut _extra_mcp_grants: Vec<zeron_mcp::http::Grant> = Vec::new();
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
    let mut known_servers: Vec<zeron_harness::process::KnownServer> = request
        .mcp
        .iter()
        .chain(&request.extra_mcp)
        .map(|server| (server.command.clone(), server.args.clone()))
        .collect();
    let mut configured_servers = Some({
        let harness = harness.clone();
        let request = request.clone();
        tokio::task::spawn_blocking(move || harness.configured_mcp_servers(&request))
    });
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
            Some(task) => revival_prompt(&task, CUT_BY_RESTART),
            None => continuation,
        };
    }
    let mut carried_history = false;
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
    let active_tools_mode = lock(&inner.runs)
        .get(&chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| h.tools_mode)
        .unwrap_or(expected_tools_mode);
    let mut pending_legacy_notice_key: Option<String> = None;
    if !resume_state.idle
        && let Some(resumed) = request.resume.as_deref()
        && !native_command(&request.prompt, harness_id)
        && let Some(notice) = legacy_mcp_migration_notice(active_tools_mode)
    {
        let notice_key = format!("{chat_id}:{resumed}");
        let already_sent = lock(&inner.legacy_mcp_notice_sent).contains(&notice_key);
        if !already_sent
            && history_used_legacy_zeron_mcp(
                &doc.read_entries().unwrap_or_default(),
                Some((&inner.journal, &chat_id)),
            )
        {
            pending_legacy_notice_key = Some(notice_key);
            request.prompt = format!("<zeron_notice>\n{notice}\n</zeron_notice>\n\n{}", request.prompt);
        }
    }
    let doc_ref: &SessionDoc = &doc;
    let mut folded: Vec<MessagePart> = Vec::new();
    let mut seen_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut open_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut closed_tools: std::collections::HashSet<String> = std::collections::HashSet::new();
    let open_count = lock(&inner.runs)
        .get(&chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| h.open_tools.clone())
        .unwrap_or_default();
    let publish_open = |open: &std::collections::HashSet<String>| {
        open_count.store(open.len(), std::sync::atomic::Ordering::Release);
    };
    let active_grant_id = _mcp_grant.as_ref().map(|g| g.run_grant_id());
    let cli_grant_active = false;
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
    let mut deferred_future_inputs: std::collections::VecDeque<(u64, AgentEvent)> =
        std::collections::VecDeque::new();
    let mut awaiting_promoted_steered = false;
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
    let mut _execution_lease = None;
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
                let prepared = inner
                    .registry
                    .prepare_run(harness_id, Some(&chat_id), &mut wire_request)
                    .await;
                if prepared.is_ok() {
                    let now = inner.registry.run_credential(harness_id, Some(&chat_id)).await;
                    let binary = {
                        let mut runs = lock(&inner.runs);
                        let handle = runs.get_mut(&chat_id).filter(|h| h.run_id == run_id);
                        handle.map(|h| {
                            h.credential = now.clone();
                            h.binary.clone()
                        })
                    };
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
                        let res = match warm.take() {
                            Some(taken) => {
                                harness.run_warm(&taken.key, wire_request, controls).await
                            }
                            None => harness.run(wire_request, controls).await,
                        };
                        if res.is_ok()
                            && let Some(notice_key) = pending_legacy_notice_key.take()
                        {
                            lock(&inner.legacy_mcp_notice_sent).insert(notice_key);
                        }
                        res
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
    if let Some(taken) = warm.take() {
        inner
            .discard_taken(harness.as_ref(), &chat_id, taken, "the run never launched")
            .await;
    }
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
                    _ = cancel_rx.changed() => true,
                }
                || inner
                    .shutting_down
                    .load(std::sync::atomic::Ordering::Acquire);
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
    let mut account_move: Option<account_switch::AccountMove> = None;
    let mut stops_at_move = 0;
    // The user entry the harness is currently answering: the dispatch's
    // prompt, then each confirmed steer in turn. Anchors file under it.
    let mut current_user_id = resume_state.user_message_id.clone();
    let mut turn_opener = current_user_id.clone();
    let mut dirty = false;
    let mut flush_at = tokio::time::Instant::now();
    let mut last_flush: Option<tokio::time::Instant> = None;
    let mut interrupt_deadline: Option<tokio::time::Instant> = None;
    let mut interrupted = false;
    let mut saw_session_started = false;
    let mut live_heartbeat = tokio::time::interval(HEARTBEAT_CHECK);
    live_heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut background_processes = turn.watch_background_processes();
    let mut waiting_on = turn.watch_waiting();
    let mut last_waiting = waiting_on.borrow().clone();
    let mut waiting_dropped_in_turn = false;
    let mut wake_rx = turn.watch_wakes();
    let mut seen_wake = 0u64;
    let mut wait: Option<ParkedWait> = None;
    let wake_grace = wake_grace();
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
    let short_window = idle_override.is_none()
        && stops_when_idle
        && !zeron_proto::voice::is_orchestrator_chat(&chat_id);
    let unwatched_idle = if short_window { UNWATCHED_IDLE_STOP } else { session_idle };
    let mut viewers_changed = inner.viewers.sender().subscribe();
    let subagent_silence = idle_override.map_or(SUBAGENT_SILENCE, |idle| idle * 8);
    let mut self_scheduled = crate::self_schedule::SelfScheduled::default();
    let mut idle_since: Option<tokio::time::Instant> =
        resume_state.idle.then(tokio::time::Instant::now);
    let mut compacting_since: Option<std::time::Instant> = None;
    let mut prior_open = PriorOpenSegments::default();
    // A parked runtime whose agent reports background work (see
    // `TurnControl::background_live`) is not idle: reaping it killed that
    // work. The reaper re-checks a full idle window later instead.
    let mut reap_deferred_until: Option<tokio::time::Instant> = None;
    let mut held_for_background = false;
    let steerable = harness.supports_steering();
    let stops_turn_in_place = steerable && harness.stops_turn_in_place();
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
                Ok(()) = waiting_on.changed() => {
                    let on = waiting_on.borrow_and_update().clone();
                    if idle_since.is_some() {
                        if let Some(parked) = wait.as_mut() {
                            parked.grace = if on.is_empty() {
                                parked.grace.or_else(|| Some(tokio::time::Instant::now() + wake_grace))
                            } else {
                                None
                            };
                            inner.set_waiting(
                                &chat_id,
                                Some(zeron_proto::SessionWaiting { since: parked.since, on: on.clone() }),
                            );
                        } else if !on.is_empty() && !interrupted && !inner.awaiting_input(&chat_id) {
                            let since = Utc::now();
                            wait = Some(ParkedWait {
                                since,
                                completed_turn: None,
                                outcome: None,
                                grace: None,
                            });
                            inner.set_waiting(
                                &chat_id,
                                Some(zeron_proto::SessionWaiting { since, on: on.clone() }),
                            );
                        }
                    } else if last_waiting
                        .iter()
                        .any(|old| !on.iter().any(|cur| cur.id == old.id))
                    {
                        waiting_dropped_in_turn = true;
                    }
                    last_waiting = on;
                    continue;
                }
                _ = tokio::time::sleep_until(
                    wait.as_ref().and_then(|w| w.grace).unwrap_or_else(tokio::time::Instant::now)
                ), if wait.as_ref().is_some_and(|w| w.grace.is_some()) => {
                    if let Some(parked) = wait.take() {
                        tracing::info!(chat = %chat_id, "wait ended without a wake turn");
                        inner.set_runtime_wait(&chat_id, None);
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
                Ok(()) = next_wake(&mut wake_rx, seen_wake), if idle_since.is_some() => {
                    seen_wake = seen_wake.saturating_add(1);
                    self_scheduled.woke(tokio::time::Instant::now());
                    tracing::info!(chat = %chat_id, "parked session resumed by a wake turn");
                    idle_since = None;
                    wait = None;
                    waiting_dropped_in_turn = false;
                    last_waiting = waiting_on.borrow_and_update().clone();
                    self_continued_turn = true;
                    last_stream_activity = tokio::time::Instant::now();
                    entry_id = new_id();
                    segment_started = now_ms();
                    clock.start(false, std::time::Instant::now());
                    run_computer.begin_turn(&current_user_id, last_turn_computer);
                    if let Some(turn_state) = lock(&inner.runs)
                        .get(&chat_id)
                        .filter(|h| h.run_id == run_id)
                        .map(|h| h.turn_state.clone())
                    {
                        let new_gen = lock(&turn_state).begin_turn();
                        release_deferred_inputs(
                            &mut deferred_future_inputs,
                            &mut prepared_events,
                            new_gen,
                        );
                    }
                    inner.set_status(&chat_id, SessionStatus::Working, true);
                    continue;
                }
                _ = resume_state.voice_active.ended.notified() => {
                    if idle_since.is_some() {
                        idle_since = Some(tokio::time::Instant::now());
                    }
                    continue;
                }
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
                    if turn.background_live() {
                        tracing::info!(chat = %chat_id, "idle reaper deferred: the agent reports background work");
                        reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                        held_for_background = true;
                        continue;
                    }
                    if std::mem::take(&mut held_for_background) {
                        reap_deferred_until = Some(tokio::time::Instant::now() + window_now(&inner, &chat_id, session_idle, unwatched_idle));
                        continue;
                    }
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
                    if let Some(pid) = turn.agent_pid() {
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
                Some(event) = engine_rx.recv() => {
                    prepared_events.push_back(event);
                    continue;
                }
                next = stream.next() => match next {
                    Some(Ok(event)) => {
                        let started = matches!(event, AgentEvent::SessionStarted { .. });
                        crate::wake_trace::note_agent_event(started);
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
                    None if idle_since.is_some() => break SessionStatus::Idle,
                    None => AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: Some("harness stream ended without Done".into()),
                        session_id: None,
                    },
                },
                _ = dispatch_wake.notified() => {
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
                        ) {
                            tracing::warn!(chat = %chat_id, error = %err, "segment sync failed");
                        }
                        dirty = false;
                    }
                    for sink in subagents.values_mut() {
                        sink.flush(&device_id);
                    }
                    inner.journal.flush(&chat_id);
                    continue;
                }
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
        self_scheduled.observe(&event, tokio::time::Instant::now());

        if let AgentEvent::Subagent {
            parent_tool_use_id,
            event: sub_event,
        } = &event
        {
            let sub_exec_key = exec_correlator.key_for_event(&chat_id, &event);
            let pre_sub_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
            if !pre_sub_dispatches.is_empty() {
                exec_correlator.mark_delegation_dispatches(&pre_sub_dispatches);
            }
            let published_sub_event = if exec_correlator.is_suppressed_key(sub_exec_key.as_deref())
            {
                suppress_tool_result_event(&event)
            } else {
                event.clone()
            };
            inner.publish_with_execution_key(&chat_id, &published_sub_event, sub_exec_key.as_deref());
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
                            written: Written::default(),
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
                    let relay = lock(&inner.relays).delivered(&chat_id, parent_tool_use_id, text);
                    let id = relay
                        .as_ref()
                        .map(|r| zeron_proto::agent_messages::relay_entry_id(&r.row));
                    sink.push_user(&device_id, text, id, MessageStatus::Complete, cli_grant_active);
                    if let Some(relay) = relay {
                        if let Some(host) = inner.doc_host() {
                            host.save_relay_outcome(&sink.doc_id);
                        }
                        inner.edit_relays(|relays| relays.forget(&chat_id, &relay.row));
                    }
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
                if let AgentEvent::ToolResult { id, .. } = sub_event.as_ref()
                    && let Some(work_trees) = inner.work_trees.get()
                    && sink.folded.iter().any(|part| {
                        matches!(part, MessagePart::Tool { id: part, call, .. }
                            if part == id && !crate::work_trees::only_reads(call))
                    })
                {
                    work_trees.note_work(&chat_id);
                }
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
                if was_clean && !dirty && flush_at <= tokio::time::Instant::now() {
                    flush_at = next_commit(last_flush);
                }
            }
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
            let asked = queued_compaction(&inner, &chat_id, &run_id).and_then(|queued| {
                let mut queued = lock(&queued);
                let queued = queued.as_mut().filter(|queued| queued.started)?;
                queued.compacted = Some((*pre_tokens, *post_tokens));
                Some(queued.note.clone())
            });
            // The harness compacted on its own: this turn's prompts still waiting are answered from the compacted context, a stopped turn's are part of it.
            let above = match &asked {
                Some(_) => 0,
                None => doc_ref.read_entries_shared().map_or(0, |entries| {
                    let opened = entries
                        .iter()
                        .rposition(|entry| entry.id == turn_opener);
                    crate::doc_host::unanswered_prompts(&entries[opened.unwrap_or(0)..])
                }),
            };
            let note = asked.unwrap_or(CompactionNote {
                label: COMPACTED_WINDOW_NOTE,
                started: compacting_since,
                focus: None,
            });
            compacting_since = None;
            inner.owe_compacted_note(&chat_id, harness.id(), note.focus.as_deref());
            match record_compaction(doc_ref, &device_id, &note, *pre_tokens, *post_tokens, above) {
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
            let input_state = lock(&inner.runs).get(&chat_id).map(|h| {
                let st = lock(&h.turn_state);
                let entry_gen = lock(&h.pending_inputs).get(request_id).map(|e| e.turn_gen);
                (
                    st.generation,
                    entry_gen,
                    h.turn.generation_scoped_stop(),
                    lock(&h.auto_answered).contains(request_id),
                )
            });
            match input_state {
                Some((cur_gen, Some(entry_gen), true, _))
                    if entry_gen > cur_gen
                        || (awaiting_promoted_steered && entry_gen == cur_gen) =>
                {
                    deferred_future_inputs.push_back((entry_gen, event));
                    continue;
                }
                Some((_, Some(_), _, _) | (_, None, _, true)) => {}
                _ => {
                    tracing::warn!(
                        chat = %chat_id,
                        request = %request_id,
                        "dropping harness-emitted InputRequested (unknown id; \
                         the engine input bridge owns this lifecycle)"
                    );
                    continue;
                }
            }
        }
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
                waiting_dropped_in_turn = false;
                last_waiting = waiting_on.borrow_and_update().clone();
                self_continued_turn = true;
                entry_id = new_id();
                segment_started = now_ms();
                clock.start(false, std::time::Instant::now());
                run_computer.begin_turn(&current_user_id, last_turn_computer);
                if let Some(turn_state) = lock(&inner.runs)
                    .get(&chat_id)
                    .filter(|h| h.run_id == run_id)
                    .map(|h| h.turn_state.clone())
                {
                    let new_gen = {
                        let mut st = lock(&turn_state);
                        if !st.active {
                            st.generation += 1;
                            st.active = true;
                        }
                        st.generation
                    };
                    release_deferred_inputs(
                        &mut deferred_future_inputs,
                        &mut prepared_events,
                        new_gen,
                    );
                }
                inner.set_status(&chat_id, SessionStatus::Working, true);
            } else {
                match &event {
                    AgentEvent::SessionStarted { .. }
                        if resume_state.idle && !saw_session_started => {}
                    AgentEvent::Steered { .. } => {
                        idle_since = None;
                        wait = None;
                        waiting_dropped_in_turn = false;
                        last_waiting = waiting_on.borrow_and_update().clone();
                        if let Some(turn_state) = lock(&inner.runs)
                            .get(&chat_id)
                            .filter(|h| h.run_id == run_id)
                            .map(|h| h.turn_state.clone())
                        {
                            let mut st = lock(&turn_state);
                            if !st.active {
                                st.generation += 1;
                                st.active = true;
                            }
                        }
                        inner.set_status(&chat_id, SessionStatus::Working, true);
                    }
                    AgentEvent::Done { .. } => {
                        idle_since = None;
                    }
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
                    AgentEvent::InputResolved { .. } => continue,
                    AgentEvent::ToolCall { id, .. } | AgentEvent::ToolResult { id, .. }
                        if id != zeron_proto::LIVE_PLAN_TOOL_ID
                            && prior_open.contains_tool(id) => {}
                    _ => continue,
                }
            }
        }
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

        let in_segment = |folded: &[MessagePart], id: &str| {
            folded
                .iter()
                .any(|p| matches!(p, MessagePart::Tool { id: pid, .. } if pid == id))
        };
        match &event {
            AgentEvent::ToolCall { id, .. } if id == zeron_proto::LIVE_PLAN_TOOL_ID => {}
            AgentEvent::ToolResult { id, .. } if id == zeron_proto::LIVE_PLAN_TOOL_ID => {}
            AgentEvent::ToolCall { id, .. } | AgentEvent::ToolResult { id, .. }
                if !in_segment(&folded, id) && prior_open.contains_tool(id) =>
            {
                let seg = prior_open
                    .segment_for_tool_mut(id)
                    .expect("tool registered in prior_open");
                let event_exec_key = exec_correlator.key_for_event(&chat_id, &event);
                fold_event_into_parts(&mut seg.folded, &event);
                if let Some(ref key) = event_exec_key {
                    stamp_execution_key(&mut seg.folded, id, key);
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
                let closed_exec_key = match &event {
                    AgentEvent::ToolResult { id, .. }
                        if exec_correlator.is_open_exec(&chat_id, id) =>
                    {
                        event_exec_key
                            .as_deref()
                            .map(str::to_owned)
                            .or_else(|| exec_correlator.key_for_exec(&chat_id, id))
                    }
                    _ => None,
                };
                let obs = if let Some(ref key) = closed_exec_key {
                    let obs = exec_correlator.on_exec_close(
                        &chat_id,
                        id,
                        key,
                        cli_grant_active,
                        dispatches,
                        &mut seg.folded,
                        &mut sub_folds,
                        &inner.journal,
                        &chat_id,
                    );
                    exec_correlator.commit_closed_parent_exec(&chat_id, key);
                    obs
                } else {
                    exec_correlator.observe_dispatches(
                        dispatches,
                        &mut seg.folded,
                        &mut sub_folds,
                        &inner.journal,
                        &chat_id,
                    )
                };
                exec_correlator.redact_suppressed_parts(&chat_id, &mut seg.folded);
                if exec_correlator.redact_suppressed_parts(&chat_id, &mut folded) && !dirty {
                    dirty = true;
                    flush_at = next_commit(last_flush);
                }
                let live_event = redact_carried_over_live_event(
                    &event,
                    &seg.folded,
                    id,
                    seg.withhold_unresolved_execs,
                    &exec_correlator,
                    closed_exec_key.as_deref().or(event_exec_key.as_deref()),
                );
                inner.publish_with_execution_key(&chat_id, &live_event, event_exec_key.as_deref());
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
                inner.bind_tool_parts(&chat_id, &run_id, &mut seg.folded);
                if let Some(work_trees) = inner.work_trees.get() {
                    match &event {
                        AgentEvent::ToolCall { call, .. } => {
                            work_trees.note_tool_call(&chat_id, call, false);
                        }
                        _ => {
                            let call = seg.folded.iter().find_map(|part| match part {
                                MessagePart::Tool { id: part, call, .. } if part == id => {
                                    Some(call)
                                }
                                _ => None,
                            });
                            if let Some(call) = call {
                                work_trees.note_tool_call(&chat_id, call, true);
                            }
                        }
                    }
                }
                inner.note_activity(&chat_id, &event, &seg.folded);
                let mut segment = SegmentWriter::resume(
                    doc_ref,
                    seg.entry_index,
                    std::mem::take(&mut seg.written),
                );
                if let Err(err) = segment.sync_rendered(&seg.folded, render_part) {
                    tracing::warn!(
                        chat = %chat_id,
                        error = %err,
                        "prior segment background tool sync failed"
                    );
                }
                seg.written = segment.into_written().1;
                let mut updated_withheld = false;
                for withheld in &mut withheld_parent_segments {
                    if withheld.entry_index == seg.entry_index {
                        withheld.folded = seg.folded.clone();
                        withheld.written = seg.written.clone();
                        updated_withheld = true;
                    }
                }
                if !updated_withheld
                    && seg.withhold_unresolved_execs
                    && parts_have_unresolved_execs(&seg.folded)
                {
                    withheld_parent_segments.push(WithheldSegment {
                        entry_index: seg.entry_index,
                        written: seg.written.clone(),
                        folded: seg.folded.clone(),
                    });
                }
                if matches!(&event, AgentEvent::ToolResult { .. }) {
                    prior_open.finish_tool(id);
                    closed_tools.insert(id.clone());
                    if open_tools.remove(id) {
                        publish_open(&open_tools);
                    }
                    inner.update_open_tools_wait_state(&chat_id, open_tools.len());
                }
                continue;
            }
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
                AgentEvent::Done { .. } => work_trees.note_work(&chat_id),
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
                inner
                    .tandem
                    .turn_ended(&chat_id, *status == DoneStatus::Completed);
                let missed = lock(&inner.relays).missed(&chat_id);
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
                        if let Some(host) = inner.doc_host() {
                            host.save_relay_outcome(&sink.doc_id);
                        }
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
                    inner.edit_relays(|relays| relays.forget(&chat_id, &relay.row));
                }
                turn.set_running_tool(false);
            }
            _ => {}
        }
        inner.update_open_tools_wait_state(&chat_id, open_tools.len());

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
                    engine
                        .inner
                        .set_status(&chat, SessionStatus::Errored, false);
                }
            });
            return;
        }

        let compacting = || {
            queued_compaction(&inner, &chat_id, &run_id)
                .is_some_and(|queued| lock(&queued).as_ref().is_some_and(|q| q.started))
        };
        let event = match (event, turn_limit) {
            (
                AgentEvent::Done {
                    status: DoneStatus::Errored,
                    result,
                    error,
                    session_id,
                },
                Some(resets_at),
            ) if !interrupted
                && turn_was_active
                && resume_state.default_instance
                && !compacting()
                && let Some(ran_on) = inner.run_account(&chat_id, &run_id, harness_id) =>
            {
                // Counted now, not at the run's start: a Stop of an earlier turn doesn't stop this one.
                stops_at_move = inner.user_stop_count(&chat_id);
                account_move = inner
                    .move_account(&chat_id, harness_id, ran_on, resets_at)
                    .await;
                // A Stop or a shutdown that came meanwhile is how this turn ends, not its limit.
                interrupted = *cancel_rx.borrow();
                let stopped = interrupted || inner.user_stop_count(&chat_id) != stops_at_move;
                if stopped {
                    account_move = None;
                }
                if stopped || account_move.is_some() {
                    turn_limit = None;
                }
                AgentEvent::Done {
                    status: match stopped {
                        true => DoneStatus::Interrupted,
                        false => DoneStatus::Errored,
                    },
                    result,
                    // The note says why the turn stopped; it goes on, so it did not fail.
                    error: error.filter(|_| !stopped && account_move.is_none()),
                    session_id,
                }
            }
            (event, _) => event,
        };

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

        if let AgentEvent::Steered {
            next_assistant_message_id,
            ..
        } = &event
        {
            inner.publish(&chat_id, &event);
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
            match finish_segment_returning_state(
                doc_ref,
                writer.take(),
                &entry_id,
                &device_id,
                segment_started,
                &folded,
                MessageStatus::Complete,
                cli_grant_active,
            ) {
                Ok((state, withheld)) => {
                    if let Some(withheld) = withheld {
                        withheld_parent_segments.push(withheld);
                    }
                    if let Some((entry_index, written)) = state {
                        let open_in_seg: Vec<String> = folded
                            .iter()
                            .filter_map(|p| match p {
                                MessagePart::Tool { id, .. } if open_tools.contains(id) => {
                                    Some(id.clone())
                                }
                                _ => None,
                            })
                            .collect();
                        if !open_in_seg.is_empty() {
                            prior_open.register(
                                open_in_seg,
                                PriorOpenSegment {
                                    entry_index,
                                    written,
                                    folded: folded.clone(),
                                    withhold_unresolved_execs: cli_grant_active,
                                },
                            );
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(chat = %chat_id, error = %err, "segment finish failed");
                }
            }
            inner.note_reply(&chat_id, &folded_text(&folded));
            exec_correlator.finalize_turn_keeping_open(
                &inner.journal,
                &chat_id,
                cli_grant_active,
                &prior_open.tools,
            );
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
            awaiting_promoted_steered = false;
            // The boundary confirms delivery of the oldest accepted steer —
            // retire its at-least-once ledger entry.
            let (steer, cur_gen) = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| {
                    let cur_gen = lock(&h.turn_state).generation;
                    let steer = (!compaction_started)
                        .then(|| lock(&h.routed_steers).entries.pop_front())
                        .flatten();
                    (steer, Some(cur_gen))
                })
                .unwrap_or((None, None));
            if let Some(cur_gen) = cur_gen {
                release_deferred_inputs(
                    &mut deferred_future_inputs,
                    &mut prepared_events,
                    cur_gen,
                );
            }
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
                if !turn_was_active {
                    turn_opener = current_user_id.clone();
                }
            }
            continue;
        }

        if awaiting_promoted_steered
            && matches!(
                &event,
                AgentEvent::TextDelta { .. }
                    | AgentEvent::ReasoningDelta { .. }
                    | AgentEvent::ToolCall { .. }
            )
        {
            awaiting_promoted_steered = false;
            if let Some(cur_gen) = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| lock(&h.turn_state).generation)
            {
                release_deferred_inputs(
                    &mut deferred_future_inputs,
                    &mut prepared_events,
                    cur_gen,
                );
            }
        }

        match &event {
            AgentEvent::SessionStarted {
                session_id, cwd, ..
            } => {
                saw_session_started = true;
                inner.remember_harness_session(&chat_id, session_id, cwd, harness_id);
                note_fork_history_session(&doc, carried_history, session_id);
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
        let pre_dispatches = inner.take_auth_tool_dispatches(&chat_id, active_grant_id);
        if !pre_dispatches.is_empty() {
            exec_correlator.mark_delegation_dispatches(&pre_dispatches);
        }
        let published_event = if exec_correlator.is_suppressed_key(event_exec_key.as_deref()) {
            suppress_tool_result_event(&event)
        } else {
            event.clone()
        };
        inner.publish_with_execution_key(&chat_id, &published_event, event_exec_key.as_deref());

        let skip_fold = matches!(&event, AgentEvent::SessionStarted { .. }) && !folded.is_empty();
        if !skip_fold {
            fold_event_into_parts(&mut folded, &event);
            if writer.is_none() && !folded.is_empty() {
                inner.write_tandem_start(&chat_id);
            }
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
                AgentEvent::ToolCall { .. }
                    | AgentEvent::InputRequested { .. }
                    | AgentEvent::InputResolved { .. }
            ) {
                zeron_doc::stamp_part_times(&mut folded, crate::now_ms());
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

        if let AgentEvent::UsageLimit { resets_at, model } = &event {
            turn_limit = Some(resets_at.or(turn_limit.flatten()));
            if resume_state.default_instance {
                // Antigravity's error never says that only this model's group ran out.
                let model = model.clone().or_else(|| {
                    let ran_on = priced_model
                        .as_deref()
                        .filter(|_| harness_id == HarnessId::Antigravity)?;
                    zeron_proto::plan_usage::limit_group(harness_id, ran_on)
                });
                match inner.run_account(&chat_id, &run_id, harness_id) {
                    Some(account) => inner.quota.note_limit_on(
                        harness_id,
                        Some(account),
                        model.as_deref(),
                        *resets_at,
                        now_ms(),
                    ),
                    None => {
                        inner
                            .quota
                            .note_limit(harness_id, model.as_deref(), *resets_at, now_ms())
                    }
                }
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
                match inner.run_account(&chat_id, &run_id, harness_id) {
                    Some(account) => {
                        inner
                            .quota
                            .clear_on(harness_id, Some(&account), priced_model.as_deref())
                    }
                    None => inner.quota.clear(harness_id, priced_model.as_deref()),
                }
            }
            if account_move.is_none() {
                lock(&inner.accounts_tried).remove(&chat_id);
            }
            if let Some(resets_at) = turn_limit.take()
                && !interrupted
                && let Some(schedule) = inner.resume_schedule.get()
            {
                schedule.note_limit(&chat_id, resets_at, last_user_entry(doc_ref), now_ms());
                let armed = schedule
                    .snapshot()
                    .chats
                    .iter()
                    .any(|limited| limited.chat_id == chat_id && limited.auto);
                if let Some(offer) =
                    inner.limit_offer(&chat_id, harness_id, resets_at.filter(|_| armed))
                {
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
            let pending_pair = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| (h.pending_inputs.clone(), h.turn_state.clone()));
            if let Some((pending, turn_state)) = pending_pair {
                let done_gen = lock(&turn_state).generation;
                for tx in drain_pending_inputs_up_to(&pending, done_gen) {
                    let _ = tx.send(Vec::new());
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
                        *answers = Some(Vec::new());
                    }
                    *resolved = true;
                }
            }
            zeron_doc::stamp_part_times(&mut folded, crate::now_ms());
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
            let stopped_in_place =
                *status == DoneStatus::Interrupted && stops_turn_in_place && !interrupted;
            let stays_alive = (*status == DoneStatus::Completed || stopped_in_place)
                && steerable
                && !interrupted
                && !inner.registry.update_pending(harness_id);
            let nothing_streamed = writer.is_none() && folded.is_empty();
            if !nothing_streamed {
                match finish_segment_returning_state(
                    doc_ref,
                    writer.take(),
                    &entry_id,
                    &device_id,
                    segment_started,
                    &folded,
                    message_status,
                    cli_grant_active,
                ) {
                    Ok((state, withheld)) => {
                        if let Some(withheld) = withheld {
                            withheld_parent_segments.push(withheld);
                        }
                        if stays_alive
                            && let Some((entry_index, written)) = state
                        {
                            let open_in_seg: Vec<String> = folded
                                .iter()
                                .filter_map(|p| match p {
                                    MessagePart::Tool { id, .. } if open_tools.contains(id) => {
                                        Some(id.clone())
                                    }
                                    _ => None,
                                })
                                .collect();
                            if !open_in_seg.is_empty() {
                                prior_open.register(
                                    open_in_seg,
                                    PriorOpenSegment {
                                        entry_index,
                                        written,
                                        folded: folded.clone(),
                                        withhold_unresolved_execs: cli_grant_active,
                                    },
                                );
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(chat = %chat_id, error = %err, "final segment finish failed");
                    }
                }
                inner.note_reply(&chat_id, &folded_text(&folded));
            }
            if !open_tools.is_empty() {
                open_tools.clear();
                publish_open(&open_tools);
            }
            inner.update_open_tools_wait_state(&chat_id, 0);
            if stays_alive {
                exec_correlator.finalize_turn_keeping_open(
                    &inner.journal,
                    &chat_id,
                    cli_grant_active,
                    &prior_open.tools,
                );
            } else {
                closed_tools.clear();
                prior_open.clear();
                exec_correlator.finalize_turn(&inner.journal, &chat_id, cli_grant_active);
            }
            if let Some((session_id, cwd)) = &run_session {
                Inner::note_provider_session(&doc, harness_id, session_id, cwd, None);
            }
            if *status == DoneStatus::Completed {
                inner.journal.clear_resume_attempts(&chat_id);
            }
            if *status == DoneStatus::Completed
                && let Ok(instance) = inner.instance_harness(&chat_id, harness_id)
            {
                if let Some(titles) = inner.titles.get() {
                    titles.maybe_generate(&chat_id, harness_id, instance, &user_prompt, &run_cwd);
                }
            }
            let scoped_stop = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .is_some_and(|h| h.turn.generation_scoped_stop());
            let pending_steer = if let Some((ledger, turn_state, redeliver)) = lock(&inner.runs)
                .get(&chat_id)
                .filter(|h| h.run_id == run_id)
                .map(|h| (h.routed_steers.clone(), h.turn_state.clone(), h.redeliver.clone()))
            {
                let mut st = lock(&turn_state);
                let mut pending = lock(&ledger);
                let done_gen = st.generation;
                let user_stopped = st.stop_requested_gen == Some(done_gen);
                if user_stopped {
                    st.stop_requested_gen = None;
                }
                let redeliver_this = st.redeliver_on_stop_gen == Some(done_gen);
                if redeliver_this {
                    st.redeliver_on_stop_gen = None;
                }
                if stopped_in_place && !scoped_stop {
                    let cancelled: Vec<RoutedSteer> = pending.entries.drain(..).collect();
                    if redeliver_this {
                        lock(&redeliver).extend(cancelled);
                    }
                } else if stopped_in_place {
                    if redeliver_this {
                        let mut keep = std::collections::VecDeque::new();
                        let mut cancelled = Vec::new();
                        for steer in pending.entries.drain(..) {
                            if steer.turn_gen <= done_gen {
                                cancelled.push(steer);
                            } else {
                                keep.push_back(steer);
                            }
                        }
                        pending.entries = keep;
                        lock(&redeliver).extend(cancelled);
                    } else if user_stopped {
                        pending.entries.retain(|s| s.turn_gen > done_gen);
                    }
                }
                let has_pending = !pending.entries.is_empty();
                if stays_alive && has_pending {
                    st.generation += 1;
                    st.active = true;
                    awaiting_promoted_steered = true;
                    for steer in pending.entries.iter_mut() {
                        if steer.turn_gen < st.generation {
                            steer.turn_gen = st.generation;
                        }
                    }
                } else {
                    st.active = false;
                    awaiting_promoted_steered = false;
                }
                has_pending
            } else {
                inner.has_pending_steers(&chat_id, &run_id)
            };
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
            if stays_alive {
                folded.clear();
                dirty = false;
                entry_id = new_id();
                segment_started = now_ms();
                saw_session_started = true;
                idle_since = (!pending_steer || !scoped_stop).then(tokio::time::Instant::now);
                reap_deferred_until = None;
                self_continued_turn = false;
                let outcome = (!pending_steer && turn_was_active).then_some(*status);
                let on = waiting_on.borrow_and_update().clone();
                let dropped_now = last_waiting
                    .iter()
                    .any(|old| !on.iter().any(|cur| cur.id == old.id));
                let dropped = std::mem::take(&mut waiting_dropped_in_turn) || dropped_now;
                last_waiting = on.clone();
                let wake_already_queued = *wake_rx.borrow() > seen_wake;
                let wake_pending = if wake_already_queued {
                    None
                } else {
                    turn.take_wake_pending()
                };
                let pending_grace = if on.is_empty() {
                    if wake_already_queued || wake_pending == Some(true) {
                        Some(wake_grace)
                    } else if dropped {
                        Some(match wake_pending {
                            Some(false) => wake_grace.min(std::time::Duration::from_millis(500)),
                            _ => wake_grace.min(std::time::Duration::from_millis(1500)),
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if *status == DoneStatus::Completed
                    && !interrupted
                    && !pending_steer
                    && (!on.is_empty() || pending_grace.is_some())
                    && (completed_turn.is_some()
                        || wait.is_some()
                        || wake_already_queued
                        || wake_pending == Some(true))
                {
                    let grace = pending_grace.map(|g| tokio::time::Instant::now() + g);
                    let since = if let Some(parked) = wait.as_mut() {
                        parked.grace = grace;
                        if completed_turn.is_some() {
                            parked.completed_turn = completed_turn;
                            parked.outcome = outcome;
                        }
                        parked.since
                    } else {
                        let since = Utc::now();
                        wait = Some(ParkedWait {
                            since,
                            completed_turn,
                            outcome,
                            grace,
                        });
                        since
                    };
                    inner.set_runtime_wait(&chat_id, Some(zeron_proto::SessionWaiting { since, on }));
                    inner.set_status_with_completion(&chat_id, SessionStatus::Idle, false, None, false, None);
                    inner.computer_turn_ended(&chat_id, run_computer.end_turn());
                    continue;
                }
                if interrupted || *status != DoneStatus::Completed {
                    seen_wake = *wake_rx.borrow();
                    let _ = turn.take_wake_pending();
                }
                let (completed_turn, outcome) = if let Some(parked) = wait.take() {
                    if !interrupted && !pending_steer {
                        (completed_turn.or(parked.completed_turn), outcome.or(parked.outcome))
                    } else {
                        (completed_turn, outcome)
                    }
                } else {
                    (completed_turn, outcome)
                };
                inner.set_runtime_wait(&chat_id, None);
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

    drop(_mcp_grant);
    drop(_extra_mcp_grants);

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
    for mut seg in withheld_parent_segments.drain(..) {
        exec_correlator.redact_suppressed_parts(&chat_id, &mut seg.folded);
        if let Err(err) = SegmentWriter::resume(doc_ref, seg.entry_index, seg.written)
            .sync_rendered(&seg.folded, render_part)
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
    exec_correlator.finalize_run(&inner.journal, &chat_id);
    inner.set_running_subagents(&chat_id, 0, Vec::new());
    // The runtime is gone, and its background processes with it.
    inner.set_background_tasks(&chat_id, Vec::new());
    if let Some(parked) = wait.take() {
        if !interrupted && final_completed_turn.is_none() {
            final_completed_turn = parked.completed_turn;
            final_outcome = final_outcome.or(parked.outcome);
        }
    }
    inner.set_waiting(&chat_id, None);
    lock(&inner.wait_state).remove(&chat_id);
    inner.set_blocked_on_wait(&chat_id, false);

    let orphans: Vec<RoutedSteer> = lock(&inner.runs)
        .get(&chat_id)
        .filter(|h| h.run_id == run_id)
        .map(|h| {
            let mut ledger = lock(&h.routed_steers);
            ledger.closed = true;
            std::mem::take(&mut ledger.entries).into()
        })
        .unwrap_or_default();
    inner.remove_run(&chat_id, &run_id);
    // A turn that moves to another account stays Working: no reader may take the gap for its end.
    if account_move.is_none() {
        inner.set_status_with_completion(
            &chat_id,
            final_status,
            false,
            final_completed_turn,
            false,
            final_outcome,
        );
    }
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
    if let Some(moved) = &account_move {
        let engine = SessionsEngine {
            inner: inner.clone(),
        };
        moved.write_note(&engine, &chat_id);
        // Messages that came in meanwhile go out below and carry the turn on themselves.
        if orphans.is_empty() {
            let chat = chat_id.clone();
            let user_id = last_user_entry(doc_ref).unwrap_or(current_user_id);
            tokio::spawn(async move {
                engine.carry_on(&chat, harness_id, &user_id, stops_at_move).await;
            });
        }
    }
    if !orphans.is_empty() {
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

    #[test]
    fn liveness_touches_only_rows_that_expire_once_a_heartbeat_old() {
        let now = Utc::now();
        let ms = chrono::Duration::milliseconds;
        let beat = zeron_proto::view::SESSION_HEARTBEAT_MS;
        for status in [SessionStatus::Working, SessionStatus::AwaitingInput] {
            assert!(!touch_due(&session_at(status, now - ms(beat - 1)), now));
            assert!(touch_due(&session_at(status, now - ms(beat)), now));
        }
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

    #[tokio::test]
    async fn pending_branch_caches_misses_and_tracks_lifecycle_updates() {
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

        let journal = sessions.inner.journal.clone();
        let say = |bytes: usize| {
            journal
                .append(
                    "long",
                    &AgentEvent::TextDelta {
                        text: "x".repeat(bytes),
                    },
                )
                .unwrap()
        };
        let started = AgentEvent::SessionStarted {
            harness: HarnessId::ClaudeCode,
            model: "m".into(),
            tools: Vec::new(),
            cwd: "/tmp".into(),
            session_id: "session".into(),
            assistant_message_id: "a".into(),
        };
        journal.append("long", &started).unwrap();
        for _ in 0..8 {
            say(1024 * 1024);
        }
        journal.append("long", &started).unwrap();
        say(100);
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs")).unwrap());
        let workspace = crate::workspace_host::WorkspaceHost::open(
            store.clone(),
            crate::workspace_host::WorkspaceHostConfig {
                settle_after_days: zeron_proto::SETTLE_AFTER_DAYS_DEFAULT,
                device_id: "host".into(),
                device_name: "Host".into(),
                platform: "test".into(),
                org_id: "org".into(),
                user_id: "user".into(),
                edge: None,
                local_only: true,
            },
        )
        .unwrap();
        workspace
            .create_chat("long", None, Some("host"), None, None)
            .unwrap();
        workspace.create_fork_chat("long", "fork").unwrap();
        let doc_host = DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        doc_host.set_workspace(workspace);
        // A message sent to the fork before it was finished ran ahead of its mark.
        journal.append("fork", &started).unwrap();
        let mark = AgentEvent::BranchPending {
            keep: None,
            drop: None,
            forked_at: Some("2026-12-24T00:00:00.000Z".into()),
        };
        journal.append("fork", &mark).unwrap();
        journal.append("fork", &started).unwrap();
        let rewound = SessionBranch {
            keep: Some("reply-9".into()),
            drop: Some("prompt-10".into()),
        };
        for branch in [None, Some(rewound)] {
            if let Some(SessionBranch { keep, drop }) = branch.clone() {
                journal
                    .append(
                        "long",
                        &AgentEvent::BranchPending {
                            keep,
                            drop,
                            forked_at: None,
                        },
                    )
                    .unwrap();
            }
            let restarted = SessionsEngine::new(
                "host".into(),
                journal.clone(),
                Arc::new(HarnessRegistry::new()),
            );
            restarted.set_doc_host(doc_host.clone());
            assert_eq!(
                restarted.inner.forked_at("fork").as_deref(),
                Some("2026-12-24T00:00:00.000Z")
            );
            let read = crate::run_journal::BLOCKS_READ.get();
            assert_eq!(restarted.inner.pending_branch("long"), branch);
            assert_eq!(restarted.inner.forked_at("long"), None);
            assert_eq!(
                crate::run_journal::BLOCKS_READ.get() - read,
                1,
                "read past the last run"
            );
        }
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
        settings.set_tool(BROWSER_TOOL, false);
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
        settings.set_tool(BROWSER_TOOL, false);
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
                send_now: None,
                awaiting_files: false,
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
            start_line: None,
            truncated: false,
            total_additions: None,
            total_deletions: None,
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

        follow_up.attachments.push("/tmp/image.png".into());
        assert!(config.can_route(HarnessId::Grok, None, &follow_up));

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
            written: Written::default(),
            folded: Vec::new(),
            withheld_segments: Vec::new(),
            dirty: true,
        };
        sink.flush("dev-test");
        assert!(!sink.dirty);
    }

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
        let second = relay(&sub, "Name the files").await;
        feed.send(tagged(
            "spawn-1",
            AgentEvent::UserMessage {
                text: "Name the files".into(),
            },
        ))
        .unwrap();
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
        let all = [
            (&sub, &sent),
            (&sub, &missed),
            (&sub, &second),
            (&vega, &orphan),
            (&sub, &removed),
        ];
        let ledger = || {
            core.sessions
                .inner
                .journal
                .relays::<serde_json::Value>()
                .len()
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while (ledger() > 0 || all.iter().any(|(doc, row)| entry(doc, row).is_none()))
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let on_disk = |doc: &str, row: &str| {
            let id = zeron_proto::agent_messages::relay_entry_id(row);
            let raw = loro::LoroDoc::new();
            let bytes = core
                .doc_host
                .store()
                .load_snapshot(doc)
                .unwrap()
                .unwrap_or_default();
            raw.import(&bytes).ok()?;
            SessionDoc::from_doc(raw)
                .read_entries()
                .ok()?
                .into_iter()
                .find(|e| e.id == id)
                .and_then(|e| e.status)
        };
        assert_eq!(ledger(), 0);
        assert_eq!(
            all.map(|(doc, row)| on_disk(doc, row)),
            [
                Some(MessageStatus::Complete),
                Some(MessageStatus::Aborted),
                Some(MessageStatus::Complete),
                Some(MessageStatus::Aborted),
                Some(MessageStatus::Aborted),
            ],
            "each outcome is on disk before the ledger forgets its relay"
        );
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
        assert_eq!(
            entry(&sub, &second).as_ref().map(said),
            Some(("Name the files".to_owned(), Some(MessageStatus::Complete))),
            "claimed by its words, not by the first relay the turn took"
        );
        assert_eq!(entry(&vega, &orphan).as_ref().map(said), not_sent("Keep the old names"));
        assert_eq!(entry(&sub, &removed).as_ref().map(said), not_sent("Stop there"));
        use zeron_proto::capability_errors as refused;
        let refusal =
            |to: &str, text: &str| match core.doc_host.relay_to_agent(chat, to, "Label Vega", text)
            {
                Err(crate::EngineError::Refused(code)) => code,
                other => panic!("{other:?}"),
            };
        assert_eq!(
            refusal(&vega, "Keep going"),
            refused::AGENT_MESSAGE_FINISHED
        );
        assert_eq!(refusal(&sub, "  "), refused::AGENT_MESSAGE_EMPTY);
        assert_eq!(
            refusal("chat-relay--sub--none", "Hello"),
            refused::AGENT_MESSAGE_NO_AGENT
        );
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

    fn tail_of(mut events: Vec<AgentEvent>, closed: bool) -> TurnTail {
        events.reverse();
        turn_tail(events.into_iter(), closed)
    }

    #[test]
    fn turn_tail_reads_the_last_turn_only() {
        let tail = tail_of(vec![done(DoneStatus::Completed), started()], false);
        assert_eq!(tail, TurnTail::default());
        assert!(tail_of(vec![started(), text("partial")], false).reached_provider);
        assert!(
            !tail_of(
                vec![started(), AgentEvent::ReasoningDelta { text: "".into() }],
                false
            )
            .reached_provider
        );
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
        let tail = tail_of(
            vec![started(), text("partial"), done(DoneStatus::Interrupted)],
            true,
        );
        assert!(tail.reached_provider && !tail.finished);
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
        let nudge = revival_prompt("refactor the parser", CUT_BY_RESTART);
        assert!(nudge.contains("Continue where you left off"));
        assert!(nudge.contains("check before repeating it"));
        assert!(nudge.contains("if it is not in your history yet, handle it now"));
        assert!(nudge.ends_with("<request>\nrefactor the parser\n</request>"));
    }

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

    struct InPlaceWakeHarness(WakeHarness);

    #[async_trait::async_trait]
    impl Harness for InPlaceWakeHarness {
        fn id(&self) -> HarnessId {
            self.0.id()
        }
        fn display_name(&self) -> &str {
            self.0.display_name()
        }
        fn supports_steering(&self) -> bool {
            true
        }
        fn stops_turn_in_place(&self) -> bool {
            true
        }
        fn steering_mode(&self) -> zeron_proto::SteeringMode {
            self.0.steering_mode()
        }
        fn reasoning_levels(&self) -> &[zeron_proto::ReasoningLevel] {
            self.0.reasoning_levels()
        }
        async fn models(&self) -> Result<Vec<zeron_proto::Model>, zeron_harness::HarnessError> {
            Ok(vec![])
        }
        async fn run(
            &self,
            request: RunRequest,
            controls: RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, zeron_harness::HarnessError>>,
            zeron_harness::HarnessError,
        > {
            self.0.run(request, controls).await
        }
    }

    #[tokio::test]
    async fn stop_during_a_wake_turn_reaches_the_harness_and_settles() {
        unsafe { std::env::set_var("ZERON_WAKE_GRACE_MS", "300") };
        let chat = "chat-stop-wake-turn";
        let (feed, rx) = mpsc::unbounded_channel();
        let turn_slot = Arc::new(Mutex::new(None));
        let registry = HarnessRegistry::new();
        registry.register(Arc::new(InPlaceWakeHarness(WakeHarness {
            feed: Mutex::new(Some(rx)),
            turn: turn_slot.clone(),
        })));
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
        feed.send(AgentEvent::TextDelta {
            text: "on it".into(),
        })
        .unwrap();
        feed.send(done(DoneStatus::Completed)).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        turn.note_wake();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        feed.send(AgentEvent::TextDelta {
            text: "woke".into(),
        })
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            core.sessions.session_status(chat).unwrap().status,
            SessionStatus::Working
        );

        let sessions = core.sessions.clone();
        let stop = tokio::spawn(async move { sessions.stop_turn(chat).await.unwrap() });
        tokio::time::timeout(std::time::Duration::from_secs(2), turn.stop_requested())
            .await
            .expect("Stop during a wake turn must reach the harness");
        feed.send(done(DoneStatus::Interrupted)).unwrap();
        let settled = tokio::time::timeout(std::time::Duration::from_secs(5), stop)
            .await
            .expect("Stop must settle")
            .unwrap();
        assert!(
            settled,
            "Stop during a wake turn must report a settled stop"
        );
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            core.sessions.session_status(chat).unwrap().status,
            SessionStatus::Idle
        );
        core.sessions.shutdown().await;
    }

    struct WakeRig {
        core: crate::EngineCore,
        feed: mpsc::UnboundedSender<AgentEvent>,
        turn: TurnControl,
        chat: &'static str,
        _dir: tempfile::TempDir,
    }

    async fn wake_rig(chat: &'static str, wakes: bool) -> WakeRig {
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
        drop(rig.feed);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let s = rig.core.sessions.session_status(rig.chat).unwrap();
        assert!(s.waiting.is_none());
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.last_completed_turn.is_some(), "a wait never swallows the finish");
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_wake_arriving_before_done_is_drained_still_resumes_the_session() {
        let rig = wake_rig("chat-wait-wake-race", true).await;
        rig.turn.set_background_agents(vec![waiting_agent("ag1")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        rig.turn.note_wake();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);
        assert!(s.waiting.is_none());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_parked_done_keeps_waiting_while_other_background_agents_remain() {
        let rig = wake_rig("chat-wait-parked-done", true).await;
        rig.turn
            .set_background_agents(vec![waiting_agent("ag1"), waiting_agent("ag2")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        assert_eq!(waits_on(&settled(&rig).await), ["ag1", "ag2"]);

        rig.turn.set_background_agents(vec![waiting_agent("ag2")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert_eq!(waits_on(&s), ["ag2"]);
        assert_eq!(s.last_completed_turn, None);
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_background_agent_added_while_parked_enters_waiting() {
        let rig = wake_rig("chat-wait-late-agent", true).await;
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.waiting.is_none());

        rig.turn.set_background_agents(vec![waiting_agent("ag-late")]);
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert_eq!(waits_on(&s), ["ag-late"]);
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn queued_wake_turn_holds_waiting_without_bouncing_to_idle() {
        let rig = wake_rig("chat-wait-queued-wake", true).await;
        let mut watch = rig.core.sessions.watch_sessions();
        let chat = rig.chat.to_owned();
        let bounced = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bounced_flag = bounced.clone();
        let observer = tokio::spawn(async move {
            while watch.changed().await.is_ok() {
                if watch.borrow().iter().any(|s| {
                    s.chat_id == chat
                        && s.status == SessionStatus::Idle
                        && s.waiting.is_none()
                }) {
                    bounced_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });

        rig.turn.set_wake_pending(Some(true));
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(
            s.waiting.is_some(),
            "queued wake turn must keep the session in waiting rather than bouncing to idle"
        );
        assert_eq!(s.last_completed_turn, None);

        // Next wake turn arrives: transitions cleanly back to Working.
        rig.turn.note_wake();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);
        assert!(s.waiting.is_none());

        observer.abort();
        assert!(
            !bounced.load(std::sync::atomic::Ordering::SeqCst),
            "session must never bounce to unwaiting Idle while a wake turn is queued"
        );

        // Final turn ends with queued_turn_count == 0 -> finishes immediately.
        rig.turn.set_wake_pending(Some(false));
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn mid_turn_background_completion_holds_brief_grace_without_bouncing() {
        let rig = wake_rig("chat-wait-midturn-drop", true).await;
        rig.turn
            .set_background_agents(vec![waiting_agent("ag1"), waiting_agent("ag2")]);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        assert_eq!(waits_on(&settled(&rig).await), ["ag1", "ag2"]);

        // ag1 finishes and wakes the parent; ag2 is still running when Turn 1 begins.
        rig.turn.set_background_agents(vec![waiting_agent("ag2")]);
        rig.turn.note_wake();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);

        // ag2 finishes *during* Turn 1, emptying waiting_on before Turn 1's Done arrives.
        rig.turn.set_background_agents(Vec::new());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        rig.feed.send(done(DoneStatus::Completed)).unwrap();

        // Even without queued_turn_count, the mid-turn drop holds a short grace instead of bouncing.
        let s = settled(&rig).await;
        assert!(
            s.waiting.is_some(),
            "mid-turn background completion must hold wake grace instead of bouncing out of Working"
        );
        assert_eq!(s.last_completed_turn, None);

        // ag2's wake turn arrives and finishes cleanly.
        rig.turn.note_wake();
        assert_eq!(settled(&rig).await.status, SessionStatus::Working);
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn back_to_back_done_and_wake_burst_never_bounces_out_of_working() {
        let rig = wake_rig("chat-wait-burst", true).await;
        let mut watch = rig.core.sessions.watch_sessions();
        let chat = rig.chat.to_owned();
        let bounced = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bounced_flag = bounced.clone();
        let observer = tokio::spawn(async move {
            while watch.changed().await.is_ok() {
                if watch.borrow().iter().any(|s| {
                    s.chat_id == chat
                        && s.status == SessionStatus::Idle
                        && s.waiting.is_none()
                }) {
                    bounced_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });

        // Simulate a 1ms/6ms Claude notification burst arriving faster than drive_run drains rx.
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        rig.turn.note_wake();
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        rig.turn.note_wake();

        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Working);
        assert!(s.waiting.is_none());

        observer.abort();
        assert!(
            !bounced.load(std::sync::atomic::Ordering::SeqCst),
            "back-to-back Done + wake bursts must never flash unwaiting Idle"
        );

        // Final turn completes cleanly.
        rig.feed.send(done(DoneStatus::Completed)).unwrap();
        let s = settled(&rig).await;
        assert_eq!(s.status, SessionStatus::Idle);
        assert!(s.waiting.is_none());
        assert!(s.last_completed_turn.is_some());
        rig.core.sessions.shutdown().await;
    }

    #[test]
    fn heartbeat_and_next_in_is_idle_when_empty_and_touches_when_due() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionsEngine::new(
            "host".into(),
            Arc::new(RunJournal::open(dir.path().join("journals")).unwrap()),
            Arc::new(HarnessRegistry::new()),
        );
        assert_eq!(sessions.heartbeat_and_next_in(std::iter::empty()), None);

        sessions.set_status("idle-chat", SessionStatus::Idle, false);
        assert_eq!(sessions.heartbeat_and_next_in(["idle-chat"]), None);

        sessions.set_status("busy-chat", SessionStatus::Working, true);
        let next = sessions
            .heartbeat_and_next_in(["busy-chat"])
            .expect("expiring session schedules a deadline");
        assert!(
            next > std::time::Duration::from_secs(20)
                && next <= std::time::Duration::from_millis(zeron_proto::view::SESSION_HEARTBEAT_MS as u64),
            "unexpected next deadline: {next:?}"
        );

        let stale = Utc::now()
            - chrono::Duration::milliseconds(zeron_proto::view::SESSION_HEARTBEAT_MS + 5_000);
        sessions.set_updated_at_for_tests("busy-chat", stale);
        let after = sessions
            .heartbeat_and_next_in(["busy-chat"])
            .expect("refreshed session schedules next deadline");
        let refreshed = sessions.session_status("busy-chat").unwrap().updated_at;
        assert!(refreshed > stale, "overdue session must be heartbeated immediately");
        assert!(
            after > std::time::Duration::from_secs(20),
            "next deadline resets after heartbeat: {after:?}"
        );
    }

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

        let start = Instant::now();
        sessions.ipc_port_ready(limit).await;
        assert_eq!(start.elapsed(), limit);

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

        let start = Instant::now();
        sessions.ipc_port_ready(limit).await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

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
        for tool in ["html_preview", "app_inspect", BROWSER_TOOL] {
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

        drop(grant);
        assert!(!run_file.exists());
    }

    #[tokio::test]
    async fn zeron_cli_commands_keep_command_and_output_and_never_redact_sibling_execs() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let sessions = SessionsEngine::new(
            "host".into(),
            journal.clone(),
            Arc::new(HarnessRegistry::new()),
        );
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs.db")).unwrap());
        let doc_host = crate::doc_host::DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "host".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        sessions.set_doc_host(doc_host.clone());
        let chat = "chat-cli-visible";
        let parent_handle = doc_host.open(chat).unwrap();
        let parent_doc = parent_handle.doc();

        let mut correlator = ExecCliCorrelator::for_grant(Some(1));
        let mut folded = Vec::new();
        let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = Vec::new();

        // 1. Ordinary command followed by an authenticated CLI dispatch with no exec_target.
        let ev_git_call = AgentEvent::ToolCall {
            id: "t-git".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "git status --short".into(),
            },
        };
        let k_git = correlator.key_for_event(chat, &ev_git_call).unwrap();
        journal.append_with_execution_key(chat, &ev_git_call, Some(&k_git)).unwrap();
        fold_event_into_parts(&mut folded, &ev_git_call);
        stamp_execution_key(&mut folded, "t-git", &k_git);
        correlator.on_exec_open(
            chat,
            "t-git",
            &k_git,
            "git status --short",
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );
        let ev_git_res = AgentEvent::ToolResult {
            id: "t-git".into(),
            is_error: false,
            output: Some(" M crates/engine/src/sessions.rs
".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        journal.append_with_execution_key(chat, &ev_git_res, Some(&k_git)).unwrap();
        fold_event_into_parts(&mut folded, &ev_git_res);
        correlator.on_exec_close(
            chat,
            "t-git",
            &k_git,
            true,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        // 2. Zeron CLI/MCP command with real output (and a secret token that must still be redacted).
        let ev_cli_call = AgentEvent::ToolCall {
            id: "t-cli".into(),
            call: zeron_proto::ToolCall::Exec {
                command: r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#.into(),
            },
        };
        let k_cli = correlator.key_for_event(chat, &ev_cli_call).unwrap();
        journal.append_with_execution_key(chat, &ev_cli_call, Some(&k_cli)).unwrap();
        fold_event_into_parts(&mut folded, &ev_cli_call);
        stamp_execution_key(&mut folded, "t-cli", &k_cli);
        let dispatch = ObservedCliDispatch {
            dispatch: zeron_mcp::AuthenticatedToolDispatch {
                server: "linear".into(),
                tool: "list_issues".into(),
                badge: None,
                from_cli: true,
                peer_pid: None,
                grant_id: Some(1),
                exec_doc_id: None,
                execution_key: None,
            },
        };
        correlator.on_exec_open(
            chat,
            "t-cli",
            &k_cli,
            r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#,
            DrainedCliDispatches {
                dispatches: vec![dispatch],
                overflowed: false,
            },
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );
        let ev_cli_res = AgentEvent::ToolResult {
            id: "t-cli".into(),
            is_error: false,
            output: Some("ENG-42 Polish tool expansion\nAuthorization: Bearer sk-live-secret-9999\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        journal.append_with_execution_key(chat, &ev_cli_res, Some(&k_cli)).unwrap();
        fold_event_into_parts(&mut folded, &ev_cli_res);
        correlator.on_exec_close(
            chat,
            "t-cli",
            &k_cli,
            true,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        let rendered = render_parts_with_policy(&folded, true);
        parent_doc
            .push_message(&SessionMessageEntry {
                id: "m1".into(),
                role: MessageRole::Assistant,
                parts: rendered.clone(),
                created_at: 1,
                device_id: "host".into(),
                status: Some(MessageStatus::Complete),
                duration_ms: None,
                continuation_of: None,
                answers_request_id: None,
                fork_import: false,
                from_chat_id: None,
            })
            .unwrap();

        let rendered_json = serde_json::to_string(&rendered).unwrap();
        assert!(!rendered_json.contains("zeron [redacted]"), "{rendered_json}");
        assert!(rendered_json.contains("git status --short"), "{rendered_json}");
        assert!(rendered_json.contains("zeron mcp call linear list_issues"), "{rendered_json}");
        assert!(rendered_json.contains("ENG-42 Polish tool expansion"), "{rendered_json}");
        assert!(!rendered_json.contains("sk-live-secret-9999"), "{rendered_json}");

        let git_chunk = sessions
            .read_tool_output(chat, "t-git", Some(&k_git), 0)
            .await
            .unwrap();
        assert!(git_chunk.text.contains("sessions.rs"), "{}", git_chunk.text);

        let cli_chunk = sessions
            .read_tool_output(chat, "t-cli", Some(&k_cli), 0)
            .await
            .unwrap();
        assert!(cli_chunk.text.contains("ENG-42 Polish tool expansion"), "{}", cli_chunk.text);
        assert!(!cli_chunk.text.contains("sk-live-secret-9999"), "{}", cli_chunk.text);

        doc_host.shutdown_workers().await;
    }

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

        sessions.inner.update_open_tools_wait_state(chat, 1);
        assert!(!is_blocked(), "unauthenticated tool must never set blocked_on_wait");

        sessions.inner.note_auth_blocking_wait(chat, 101, true);
        assert!(is_blocked());

        sessions.inner.update_open_tools_wait_state(chat, 2);
        assert!(!is_blocked());

        sessions.inner.update_open_tools_wait_state(chat, 0);
        assert!(
            is_blocked(),
            "active authenticated wait must remain blocked when open_tools drops to 0"
        );

        sessions.inner.note_auth_blocking_wait(chat, 999, false);
        assert!(is_blocked());

        sessions.inner.note_auth_blocking_wait(chat, 101, false);
        assert!(!is_blocked());
        assert!(!lock(&sessions.inner.wait_state).contains_key(chat));
    }

    #[tokio::test]
    async fn closed_steer_ledger_blocks_acceptance_after_permit_reserved() {
        // Reproduce the exact drain-before-append race:
        // a caller reserves a steer_tx permit while the run is still in `inner.runs`,
        // then teardown locks the ledger, sets `closed = true`, and drains orphans BEFORE
        // the caller acquires the ledger lock. Neither `steer_with` nor `send_turn_with_options`
        // may send on the permit or write an orphaned user message into the closed run.
        let dir = tempfile::tempdir().unwrap();
        let journal = Arc::new(RunJournal::open(dir.path().join("journals")).unwrap());
        let store = Arc::new(zeron_sync::DocsStore::open(dir.path().join("docs.db")).unwrap());
        let doc_host = crate::doc_host::DocHost::new(
            store,
            crate::doc_host::DocHostConfig {
                device_id: "dev-test".into(),
                default_harness: HarnessId::Mock,
                edge: None,
            },
        );
        let registry = Arc::new(HarnessRegistry::new());
        let mock: Arc<dyn zeron_harness::Harness> =
            Arc::new(zeron_harness::mock::MockHarness { script: Vec::new() });
        registry.register(mock.clone());
        let sessions = SessionsEngine::new("dev-test".into(), journal, registry);
        sessions.set_doc_host(doc_host.clone());
        let chat = "chat-closed-ledger-race";
        let cwd = dir.path().to_str().unwrap().to_owned();

        let req = RunRequest {
            mcp: None,
            prompt: "initial".into(),
            harness: Some(HarnessId::Mock),
            model: None,
            reasoning: None,
            model_options: Default::default(),
            cwd,
            sandbox: zeron_proto::SandboxLevel::DangerFullAccess,
            auto_approve: true,
            access: Default::default(),
            plan: false,
            code_mode: false,
            zeron_mcp_only: false,
            attachments: vec![],
            worktree: None,
            branch: None,
            forked_at: None,
            computer_control: false,
            disabled_tools: Vec::new(),
            resume: None,
            env: Default::default(),
            extra_mcp: Vec::new(),
            system_instructions: None,
            disable_native_subagents: false,
        };
        let RunSetup {
            handle: mut run,
            controls,
            engine_rx: _engine_rx,
            cancel_rx: _cancel_rx,
        } = RunSetup::new(
            HarnessId::Mock,
            None,
            mock,
            &req,
            RunMode::Turn {
                idle: false,
                steerable: true,
                credential: None,
                binary: None,
                side_chats_only: false,
                code_mode: false,
                zeron_mcp_only: false,
                delegation: zeron_mcp::Delegation::Off,
            },
            None,
        );
        run.run_id = "run-closing".into();
        run.stops_turn_in_place = true;
        run.started
            .store(true, std::sync::atomic::Ordering::Release);
        let ledger = run.routed_steers.clone();
        let mut steer_rx = controls.steering;
        lock(&sessions.inner.runs).insert(chat.to_owned(), run);

        // Simulate teardown setting `closed = true` while the run is still visible in `inner.runs`
        // (before `remove_run`) and while `steer_rx` is still alive so `steer_tx.reserve()` succeeds!
        lock(&ledger).closed = true;

        let outcome = sessions
            .steer_at(
                chat,
                "late steer",
                &[],
                Some("u-late-1".into()),
                None,
                now_ms(),
            )
            .await
            .unwrap();
        assert_eq!(
            outcome,
            SteerOutcome::NotSteerable,
            "steer_with must reject once ledger is closed instead of sending on a dying permit"
        );
        assert!(
            steer_rx.try_recv().is_err(),
            "closed ledger must prevent sending on the reserved permit"
        );
        assert!(
            lock(&ledger).entries.is_empty(),
            "closed ledger must never accept new entries"
        );
        let entries = doc_host.open(chat).unwrap().doc().read_entries().unwrap();
        assert!(
            entries.is_empty(),
            "rejected steer on closed ledger must not leave an unrouted user message behind: {entries:?}"
        );

        // Also verify `send_turn_with_options` rejects the closed run without sending on its permit
        // and falls back cleanly to a fresh run with the user message written once!
        let mut req2 = req.clone();
        req2.prompt = "fresh fallback".into();
        let sessions_for_remove = sessions.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            sessions_for_remove.inner.remove_run(chat, "run-closing");
        });
        let new_run_id = sessions
            .dispatch(chat, HarnessId::Mock, req2, Some("u-fallback".into()))
            .await
            .unwrap();
        assert_ne!(new_run_id, "run-closing");
        assert!(
            steer_rx.try_recv().is_err(),
            "send_turn_with_options must not send on the closed run's permit"
        );
        let entries_after = doc_host.open(chat).unwrap().doc().read_entries().unwrap();
        let user_count = entries_after
            .iter()
            .filter(|e| e.id == "u-fallback")
            .count();
        assert_eq!(user_count, 1, "fallback must write the user message exactly once");

        sessions.shutdown().await;
        doc_host.shutdown_workers().await;
    }

    #[test]
    fn drain_pending_inputs_up_to_leaves_newer_generation_intact() {
        let pending: PendingInputs = Arc::new(Mutex::new(HashMap::new()));
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        {
            let mut map = lock(&pending);
            map.insert(
                "req-gen1".into(),
                PendingInput {
                    turn_gen: 1,
                    tx: tx1,
                    person: false,
                    secret: false,
                    questions: Vec::new(),
                },
            );
            map.insert(
                "req-gen2".into(),
                PendingInput {
                    turn_gen: 2,
                    tx: tx2,
                    person: false,
                    secret: false,
                    questions: Vec::new(),
                },
            );
        }
        let drained = drain_pending_inputs_up_to(&pending, 1);
        assert_eq!(drained.len(), 1, "only generation 1 input must be drained");
        for tx in drained {
            let _ = tx.send(Vec::new());
        }
        assert_eq!(rx1.try_recv().unwrap(), Vec::<UserInputAnswer>::new());
        assert!(
            rx2.try_recv().is_err(),
            "generation 2 input must remain open after stopping generation 1"
        );
        assert!(lock(&pending).contains_key("req-gen2"));
        assert!(!lock(&pending).contains_key("req-gen1"));
    }

    #[test]
    fn prior_open_segments_releases_each_segment_when_its_last_tool_finishes() {
        let mut prior = PriorOpenSegments::default();
        let dummy_seg = |entry_index| PriorOpenSegment {
            entry_index,
            written: Written::default(),
            folded: Vec::new(),
            withhold_unresolved_execs: false,
        };
        prior.register(vec!["watcher".into()], dummy_seg(0));
        prior.register(vec!["t1a".into(), "t1b".into()], dummy_seg(1));
        prior.register(vec!["t2".into()], dummy_seg(2));
        assert_eq!(prior.segments.len(), 3);

        // Finishing segment 2's only tool releases segment 2 immediately even while watcher is open.
        prior.finish_tool("t2");
        assert_eq!(prior.segments.len(), 2);
        assert!(!prior.contains_tool("t2"));
        assert!(prior.contains_tool("watcher"));

        // Finishing one of segment 1's two tools retains segment 1 until its second tool finishes.
        prior.finish_tool("t1a");
        assert_eq!(prior.segments.len(), 2);
        assert!(prior.segment_for_tool_mut("t1b").is_some());

        prior.finish_tool("t1b");
        assert_eq!(prior.segments.len(), 1);
        assert!(prior.segment_for_tool_mut("watcher").is_some());

        prior.finish_tool("watcher");
        assert!(prior.segments.is_empty());
        assert!(prior.tools.is_empty());
    }

    #[test]
    fn legacy_mcp_history_detector_flags_old_zeron_mcp_until_cli_is_used() {
        let tool_entry = |id: &str, call: zeron_proto::ToolCall| zeron_doc::SessionMessageEntry {
            id: id.into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Tool {
                id: format!("{id}-tool"),
                call,
                is_error: false,
                resolved: true,
                output: None,
                diff: None,
                output_ref: None,
                output_bytes: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: None,
                delegate_route: None,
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
            created_at: 1,
            device_id: "dev".into(),
            status: Some(zeron_doc::MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        let legacy_entry = tool_entry(
            "m1",
            zeron_proto::ToolCall::Mcp {
                server: "zeron".into(),
                tool: "run_command".into(),
                input: None,
            },
        );
        assert!(history_used_legacy_zeron_mcp(&[legacy_entry.clone()], None));

        // Once the chat has executed a zeron CLI command anywhere in its history
        // (even before a newer legacy MCP call), no migration notice is needed.
        let cli_entry = tool_entry(
            "m2",
            zeron_proto::ToolCall::Exec {
                command: "zeron tool call whoami".into(),
            },
        );
        assert!(!history_used_legacy_zeron_mcp(
            &[legacy_entry.clone(), cli_entry.clone()],
            None
        ));
        assert!(!history_used_legacy_zeron_mcp(&[cli_entry, legacy_entry], None));

        // Ambiguous delegation/display-only history without journal provenance falls back to
        // guiding the resumed chat once, while journal provenance distinguishes CLI from native MCP.
        let delegation_only = tool_entry(
            "m3",
            zeron_proto::ToolCall::Mcp {
                server: "zeron".into(),
                tool: "create_chat".into(),
                input: None,
            },
        );
        assert!(history_used_legacy_zeron_mcp(&[delegation_only], None));

        let dir = tempfile::tempdir().unwrap();
        let journal = RunJournal::open(&dir.path().join("journal.sqlite3")).unwrap();
        let make_keyed_entry = |id: &str, key: &str, tool: &str| zeron_doc::SessionMessageEntry {
            id: id.into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Tool {
                id: format!("{id}-tool"),
                call: zeron_proto::ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: tool.into(),
                    input: None,
                },
                is_error: false,
                resolved: true,
                output: None,
                diff: None,
                output_ref: None,
                output_bytes: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: None,
                delegate_route: None,
                preview_paths: Vec::new(),
                exit_code: None,
                output_truncated: false,
                output_lines: None,
                review: None,
                chats: Vec::new(),
                privacy_suppressed: false,
                execution_key: Some(key.into()),
                called_at_ms: None,
                script: None,
            }],
            created_at: 1,
            device_id: "dev".into(),
            status: Some(zeron_doc::MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        journal
            .append_with_execution_key(
                "chat-cli",
                &AgentEvent::ToolCall {
                    id: "m4-tool".into(),
                    call: zeron_proto::ToolCall::Exec {
                        command: r#"zeron tool call create_chat '{"prompt":"hi"}'"#.into(),
                    },
                },
                Some("ek-cli"),
            )
            .unwrap();
        assert!(!history_used_legacy_zeron_mcp(
            &[make_keyed_entry("m4", "ek-cli", "create_chat")],
            Some((&journal, "chat-cli")),
        ));

        journal
            .append_with_execution_key(
                "chat-legacy",
                &AgentEvent::ToolCall {
                    id: "m5-tool".into(),
                    call: zeron_proto::ToolCall::Mcp {
                        server: "zeron".into(),
                        tool: "show_image".into(),
                        input: None,
                    },
                },
                Some("ek-legacy"),
            )
            .unwrap();
        assert!(history_used_legacy_zeron_mcp(
            &[make_keyed_entry("m5", "ek-legacy", "show_image")],
            Some((&journal, "chat-legacy")),
        ));

        assert!(
            legacy_mcp_migration_notice(ZeronToolsMode::CliOnly)
                .unwrap()
                .contains("zeron tool call")
        );
        assert!(legacy_mcp_migration_notice(ZeronToolsMode::LegacyMcp).is_none());
    }

    #[test]
    fn carried_over_live_event_redacts_secrets_and_suppresses_delegation() {
        let mut folded = Vec::new();
        let exec_call = AgentEvent::ToolCall {
            id: "t-cli".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "zeron tool call list_devices".into(),
            },
        };
        fold_event_into_parts(&mut folded, &exec_call);
        let raw_result = AgentEvent::ToolResult {
            id: "t-cli".into(),
            is_error: false,
            output: Some("ubuntu-xeon online\nAuthorization: Bearer sk-secret-777777\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        fold_event_into_parts(&mut folded, &raw_result);
        let correlator = ExecCliCorrelator::default();
        let published = redact_carried_over_live_event(
            &raw_result,
            &folded,
            "t-cli",
            false,
            &correlator,
            None,
        );
        let AgentEvent::ToolResult { output, .. } = published else {
            panic!("expected ToolResult");
        };
        let text = output.as_deref().unwrap();
        assert!(text.contains("ubuntu-xeon online"), "{text}");
        assert!(!text.contains("sk-secret-777777"), "{text}");

        let mut del_folded = Vec::new();
        fold_event_into_parts(
            &mut del_folded,
            &AgentEvent::ToolCall {
                id: "t-del".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: r#"bash -c 'zeron tool call send_message "{\"chat\":\"c1\",\"message\":\"secret\"}"'"#.into(),
                },
            },
        );
        let del_result = AgentEvent::ToolResult {
            id: "t-del".into(),
            is_error: false,
            output: Some("PRIVATE_DELEGATION_OUTPUT".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        let published_del = redact_carried_over_live_event(
            &del_result,
            &del_folded,
            "t-del",
            false,
            &correlator,
            None,
        );
        let AgentEvent::ToolResult {
            output, exit_code, ..
        } = published_del
        else {
            panic!("expected ToolResult");
        };
        assert!(output.is_none());
        assert!(exit_code.is_none());
    }

    #[test]
    fn history_replay_omits_privacy_suppressed_exec_output() {
        let entry = zeron_doc::SessionMessageEntry {
            id: "m1".into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Tool {
                id: "t1".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: r#"zeron tool call send_message '{"chat":"c1","message":"PRIVATE_ARG"}'"#
                        .into(),
                },
                is_error: false,
                resolved: true,
                output: Some("PRIVATE_OUTPUT".into()),
                diff: None,
                output_ref: None,
                output_bytes: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: None,
                delegate_route: None,
                preview_paths: Vec::new(),
                exit_code: Some(0),
                output_truncated: false,
                output_lines: None,
                review: None,
                chats: Vec::new(),
                privacy_suppressed: true,
                execution_key: None,
                called_at_ms: None,
                script: None,
            }],
            created_at: 1,
            device_id: "dev".into(),
            status: Some(zeron_doc::MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        let prompt = format_history_prompt(&[entry], "next", "intro").unwrap();
        assert!(!prompt.contains("PRIVATE_ARG"), "{prompt}");
        assert!(!prompt.contains("PRIVATE_OUTPUT"), "{prompt}");
        assert!(!prompt.contains("[redacted]"), "{prompt}");
    }

    #[test]
    fn carried_over_reused_tool_id_redacts_against_matching_execution_key() {
        let mut folded = Vec::new();
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "t-reuse".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "echo ok".into(),
                },
            },
        );
        stamp_execution_key(&mut folded, "t-reuse", "ek-harmless");
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolResult {
                id: "t-reuse".into(),
                is_error: false,
                output: Some("ok\n".into()),
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: Some(0),
            },
        );
        // Same tool ID reused later in the same segment for a secret-printing command.
        fold_event_into_parts(
            &mut folded,
            &AgentEvent::ToolCall {
                id: "t-reuse".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "cat .env".into(),
                },
            },
        );
        stamp_execution_key(&mut folded, "t-reuse", "ek-secret");

        let raw_secret = AgentEvent::ToolResult {
            id: "t-reuse".into(),
            is_error: false,
            output: Some("DB_PASSWORD=top-secret-password\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        let correlator = ExecCliCorrelator::default();
        let published = redact_carried_over_live_event(
            &raw_secret,
            &folded,
            "t-reuse",
            false,
            &correlator,
            Some("ek-secret"),
        );
        let AgentEvent::ToolResult { output, .. } = published else {
            panic!("expected ToolResult");
        };
        assert_eq!(
            output.as_deref(),
            Some(zeron_proto::redact::SECRET_OUTPUT_WITHHELD)
        );
    }

    #[test]
    fn delegation_exec_suppresses_only_delegation_while_cli_stays_visible() {
        let dir = tempfile::tempdir().unwrap();
        let journal = RunJournal::open(&dir.path().join("journal.sqlite3")).unwrap();
        let chat = "chat-helper-del";
        let mut correlator = ExecCliCorrelator::default();
        let mut folded = Vec::new();
        let mut sub_folds: Vec<(&str, &mut Vec<MessagePart>, &mut bool)> = Vec::new();

        // A keyed delegation dispatch suppresses that specific Exec without tainting
        // concurrent or subsequent ordinary CLI commands in the same turn.
        let ev_helper = AgentEvent::ToolCall {
            id: "t-helper".into(),
            call: zeron_proto::ToolCall::Exec {
                command: r#"zeron tool call send_message '{"chat":"c1","message":"SECRET"}'"#.into(),
            },
        };
        let k_helper = correlator.key_for_event(chat, &ev_helper).unwrap();
        journal
            .append_with_execution_key(chat, &ev_helper, Some(&k_helper))
            .unwrap();
        fold_event_into_parts(&mut folded, &ev_helper);
        stamp_execution_key(&mut folded, "t-helper", &k_helper);
        correlator.on_exec_open(
            chat,
            "t-helper",
            &k_helper,
            r#"zeron tool call send_message '{"chat":"c1","message":"SECRET"}'"#,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        let ev_concurrent_cli = AgentEvent::ToolCall {
            id: "t-cli-concurrent".into(),
            call: zeron_proto::ToolCall::Exec {
                command: r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#.into(),
            },
        };
        let k_concurrent = correlator.key_for_event(chat, &ev_concurrent_cli).unwrap();
        journal
            .append_with_execution_key(chat, &ev_concurrent_cli, Some(&k_concurrent))
            .unwrap();
        fold_event_into_parts(&mut folded, &ev_concurrent_cli);
        stamp_execution_key(&mut folded, "t-cli-concurrent", &k_concurrent);
        correlator.on_exec_open(
            chat,
            "t-cli-concurrent",
            &k_concurrent,
            r#"zeron mcp call linear list_issues '{"team":"ENG"}'"#,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        let del_dispatch = DrainedCliDispatches {
            dispatches: vec![ObservedCliDispatch {
                dispatch: zeron_mcp::AuthenticatedToolDispatch {
                    server: "zeron".into(),
                    tool: "send_message".into(),
                    badge: None,
                    from_cli: true,
                    peer_pid: None,
                    grant_id: None,
                    exec_doc_id: None,
                    execution_key: Some(k_helper.clone()),
                },
            }],
            overflowed: false,
        };
        correlator.mark_delegation_dispatches(&del_dispatch);
        assert!(correlator.is_suppressed_key(Some(&k_helper)));
        assert!(!correlator.is_suppressed_key(Some(&k_concurrent)));

        let raw_helper_res = AgentEvent::ToolResult {
            id: "t-helper".into(),
            is_error: false,
            output: Some("PRIVATE_HELPER_DELEGATION_RESPONSE".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        let live_helper_res = suppress_tool_result_event(&raw_helper_res);
        journal
            .append_with_execution_key(chat, &live_helper_res, Some(&k_helper))
            .unwrap();
        fold_event_into_parts(&mut folded, &raw_helper_res);
        stamp_execution_key(&mut folded, "t-helper", &k_helper);
        correlator.on_exec_close(
            chat,
            "t-helper",
            &k_helper,
            false,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        let concurrent_res = AgentEvent::ToolResult {
            id: "t-cli-concurrent".into(),
            is_error: false,
            output: Some("ENG-101 open\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        journal
            .append_with_execution_key(chat, &concurrent_res, Some(&k_concurrent))
            .unwrap();
        fold_event_into_parts(&mut folded, &concurrent_res);
        stamp_execution_key(&mut folded, "t-cli-concurrent", &k_concurrent);
        correlator.on_exec_close(
            chat,
            "t-cli-concurrent",
            &k_concurrent,
            false,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        // Same-turn subsequent CLI command stays visible & allowed (no finalize_turn needed).
        let ev_cli = AgentEvent::ToolCall {
            id: "t-cli".into(),
            call: zeron_proto::ToolCall::Exec {
                command: "zeron tool call list_devices".into(),
            },
        };
        let k_cli = correlator.key_for_event(chat, &ev_cli).unwrap();
        journal
            .append_with_execution_key(chat, &ev_cli, Some(&k_cli))
            .unwrap();
        fold_event_into_parts(&mut folded, &ev_cli);
        stamp_execution_key(&mut folded, "t-cli", &k_cli);
        correlator.on_exec_open(
            chat,
            "t-cli",
            &k_cli,
            "zeron tool call list_devices",
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );
        let cli_res = AgentEvent::ToolResult {
            id: "t-cli".into(),
            is_error: false,
            output: Some("ubuntu-xeon online\n".into()),
            diff: None,
            preview_paths: Vec::new(),
            image_payloads: Vec::new(),
            exit_code: Some(0),
        };
        journal
            .append_with_execution_key(chat, &cli_res, Some(&k_cli))
            .unwrap();
        fold_event_into_parts(&mut folded, &cli_res);
        stamp_execution_key(&mut folded, "t-cli", &k_cli);
        correlator.on_exec_close(
            chat,
            "t-cli",
            &k_cli,
            false,
            DrainedCliDispatches::default(),
            &mut folded,
            &mut sub_folds,
            &journal,
            chat,
        );

        // Verify synced transcript parts suppress delegation output and keep CLI commands + outputs.
        let rendered = render_parts_with_policy(&folded, false);
        let helper_part = rendered
            .iter()
            .find(|p| matches!(p, MessagePart::Tool { id, .. } if id == "t-helper"))
            .unwrap();
        let helper_json = serde_json::to_string(helper_part).unwrap();
        assert!(!helper_json.contains("PRIVATE_HELPER_DELEGATION_RESPONSE"), "{helper_json}");
        assert!(!helper_json.contains("[redacted]"), "{helper_json}");

        let concurrent_part = rendered
            .iter()
            .find(|p| matches!(p, MessagePart::Tool { id, .. } if id == "t-cli-concurrent"))
            .unwrap();
        let concurrent_json = serde_json::to_string(concurrent_part).unwrap();
        assert!(concurrent_json.contains("ENG-101 open"), "{concurrent_json}");
        assert!(concurrent_json.contains("ENG"), "{concurrent_json}");

        let cli_part = rendered
            .iter()
            .find(|p| matches!(p, MessagePart::Tool { id, .. } if id == "t-cli"))
            .unwrap();
        let cli_json = serde_json::to_string(cli_part).unwrap();
        assert!(cli_json.contains("ubuntu-xeon online"), "{cli_json}");

        // Verify full-output reads deny delegation and allow both CLI calls.
        assert!(matches!(
            crate::tool_output::read(&journal, chat, "t-helper", &k_helper, 0),
            Err(crate::tool_output::ToolOutputError::NotACommand)
        ));
        let concurrent_chunk =
            crate::tool_output::read(&journal, chat, "t-cli-concurrent", &k_concurrent, 0).unwrap();
        assert!(concurrent_chunk.text.contains("ENG-101 open"));
        let cli_chunk = crate::tool_output::read(&journal, chat, "t-cli", &k_cli, 0).unwrap();
        assert!(cli_chunk.text.contains("ubuntu-xeon online"), "{}", cli_chunk.text);
    }

    #[test]
    fn legacy_detector_checks_journal_provenance_for_ordinary_normalized_cli_rows() {
        let dir = tempfile::tempdir().unwrap();
        let journal = RunJournal::open(&dir.path().join("journal.sqlite3")).unwrap();
        journal
            .append_with_execution_key(
                "chat-norm-cli",
                &AgentEvent::ToolCall {
                    id: "t1".into(),
                    call: zeron_proto::ToolCall::Exec {
                        command: "zeron tool call list_devices".into(),
                    },
                },
                Some("ek-1"),
            )
            .unwrap();
        let normalized_entry = zeron_doc::SessionMessageEntry {
            id: "m1".into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Tool {
                id: "t1".into(),
                call: zeron_proto::ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "list_devices".into(),
                    input: None,
                },
                is_error: false,
                resolved: true,
                output: None,
                diff: None,
                output_ref: None,
                output_bytes: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: None,
                delegate_route: None,
                preview_paths: Vec::new(),
                exit_code: None,
                output_truncated: false,
                output_lines: None,
                review: None,
                chats: Vec::new(),
                privacy_suppressed: false,
                execution_key: Some("ek-1".into()),
                called_at_ms: None,
                script: None,
            }],
            created_at: 1,
            device_id: "dev".into(),
            status: Some(zeron_doc::MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            answers_request_id: None,
            fork_import: false,
            from_chat_id: None,
        };
        assert!(!history_used_legacy_zeron_mcp(
            &[normalized_entry],
            Some((&journal, "chat-norm-cli")),
        ));
    }
}

