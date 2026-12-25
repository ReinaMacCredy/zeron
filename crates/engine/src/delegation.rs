use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zeron_doc::{MessagePart, MessageRole, MessageStatus, SessionCommandPayload};
use zeron_proto::{
    Chat, CohortDisposition, CompletionWake, DelegatedInput, DelegatedStatus, DelegatedTask, DelegatedTaskView,
    DelegationBaseline, DelegationMode, DeliveryState, DoneStatus, HarnessId, Order, Session, SessionStatus, WaitingKind,
    WaitingOn, WakeItem, WakeKind, WakeNotice, delegation,
};

use crate::doc_host::DocHost;
use crate::sessions::SessionsEngine;
use crate::workspace_host::WorkspaceHost;

mod commands;
pub use commands::{CommandEnd, CommandOutcome, CommandWait};

const RESULT_LIMIT: usize = 12_000;
const KEEP_SETTLED: chrono::Duration = chrono::Duration::days(3);
const KEEP_PER_PARENT: usize = 100;
const HOLDS_MACHINE: chrono::Duration = chrono::Duration::minutes(30);
const QUESTION_RETRY: Duration = Duration::from_millis(500);
const MAX_WAKE_TRIES: u32 = 8;
const TAKEN_OVER: &str = "The person took this thread over: it works for them now, goes on without you, and reports to you no more. Don't wait for it or do its work again. If it ran a step of your plan, that step has no thread now: ask the person whether to hand it out again, or mark it done or skipped.";
/// What the id of a wake's row starts with.
pub(crate) const WAKE_ROW: &str = "delegated-";

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub coalesce: Duration,
    pub question_grace: Duration,
    pub tick: Duration,
    pub reply_local: Duration,
    pub reply_remote: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            coalesce: Duration::from_millis(800),
            question_grace: Duration::from_secs(5),
            tick: Duration::from_secs(5),
            reply_local: Duration::from_secs(5),
            reply_remote: Duration::from_secs(120),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTask {
    pub parent_chat_id: String,
    pub parent_turn_id: String,
    pub child_chat_id: String,
    pub target_device_id: String,
    pub message_id: String,
    pub harness: HarnessId,
    pub model: Option<String>,
    pub title: String,
    pub mode: DelegationMode,
    pub completion_wake: CompletionWake,
    pub baseline: DelegationBaseline,
}

/// The last task of each chat is kept on that chat's row (`Order`); the file holds the rest: how
/// it was answered, what came before it, a task whose chat is gone, stopped turns and commands.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct State {
    tasks: Vec<DelegatedTask>,
    /// By task, for those on rows: a reply is too long for a row every device holds.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    results: BTreeMap<String, String>,
    stopped: Vec<(String, String)>,
    commands: Vec<CommandWait>,
    /// First messages of handed threads an older build took in, before the row said so.
    handed: Vec<String>,
    on_rows: bool,
}

#[derive(Default)]
struct Saved {
    orders: HashMap<String, Order>,
    file: Vec<u8>,
}

#[derive(Clone)]
pub struct Delegations {
    inner: Arc<Store>,
}

struct Store {
    path: PathBuf,
    state: Mutex<State>,
    rows: std::sync::OnceLock<(WorkspaceHost, HarnessId)>,
    /// Held from a change until it is saved, so the last one made is the last one written.
    saved: Mutex<Saved>,
    changed: tokio::sync::watch::Sender<u64>,
    timing: Mutex<Timing>,
    finalizing: Mutex<HashSet<String>>,
    waking: Mutex<HashSet<String>>,
    backoff: Mutex<HashMap<String, (u32, tokio::time::Instant)>>,
    asked: Mutex<HashMap<String, tokio::time::Instant>>,
    watch_woken: Arc<Mutex<HashSet<(String, String)>>>,
    seen_access: Mutex<HashMap<String, zeron_proto::AccessMode>>,
    work_back: Mutex<Option<WorkBack>>,
    last_live: Mutex<HashMap<String, DateTime<Utc>>>,
}

pub(crate) type WorkBack =
    Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, Option<zeron_proto::TaskWork>> + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Delegations {
    pub fn open(store_root: &Path) -> Self {
        let path = store_root.join("delegated-tasks.json");
        let mut state: State = std::fs::read(&path)
            .ok()
            .and_then(|bytes| match serde_json::from_slice(&bytes) {
                Ok(state) => Some(state),
                Err(error) => {
                    tracing::error!(%error, "delegated tasks couldn't be read; starting over");
                    None
                }
            })
            .unwrap_or_default();
        nobody_blocks(&mut state.tasks);
        Self {
            inner: Arc::new(Store {
                path,
                state: Mutex::new(state),
                rows: std::sync::OnceLock::new(),
                saved: Mutex::default(),
                changed: tokio::sync::watch::channel(0).0,
                timing: Mutex::new(Timing::default()),
                finalizing: Mutex::default(),
                waking: Mutex::default(),
                backoff: Mutex::default(),
                asked: Mutex::default(),
                watch_woken: Arc::default(),
                seen_access: Mutex::default(),
                work_back: Mutex::default(),
                last_live: Mutex::default(),
            }),
        }
    }

    #[doc(hidden)]
    pub fn set_timing(&self, timing: Timing) {
        *lock(&self.inner.timing) = timing;
        self.inner.changed.send_modify(|n| *n += 1);
    }

    pub(crate) fn set_work_back(&self, fetch: WorkBack) {
        lock(&self.inner.work_back).get_or_insert(fetch);
    }

    /// The fetch holds the engine, which holds these tasks: kept past its shutdown, it is never freed.
    pub(crate) fn drop_work_back(&self) {
        lock(&self.inner.work_back).take();
    }

    fn timing(&self) -> Timing {
        *lock(&self.inner.timing)
    }

    /// Reads back what is on the rows, and moves there what an older build left in the file.
    pub(crate) fn attach(&self, rows: &WorkspaceHost, default_harness: HarnessId) {
        let mut found = orders_of(rows, default_harness, |_| true);
        let mut saved = lock(&self.inner.saved);
        let _ = self.inner.rows.set((rows.clone(), default_harness));
        let state = {
            let mut state = lock(&self.inner.state);
            if !state.on_rows && !state.tasks.is_empty() {
                let aside = self.inner.path.with_extension("before-rows.json");
                if let Err(error) = std::fs::copy(&self.inner.path, aside) {
                    tracing::warn!(%error, "delegated tasks weren't copied aside");
                }
            }
            state.on_rows = true;
            let mut results = std::mem::take(&mut state.results);
            // (Still in the file's own tasks when the move to rows was cut off half way.)
            for task in &mut found {
                let in_file = state.tasks.iter_mut().find(|t| t.task_id == task.task_id);
                task.result = results.remove(&task.task_id).or_else(|| in_file?.result.take());
            }
            state.tasks.retain(|task| found.iter().all(|t| t.task_id != task.task_id));
            state.tasks.append(&mut found);
            state.tasks.sort_by_key(|task| task.created_at);
            nobody_blocks(&mut state.tasks);
            prune(&mut state);
            state.clone()
        };
        saved.orders = rows
            .read_chats()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|chat| chat.order.map(|order| (chat.id, order)))
            .filter(|(_, order)| state.tasks.iter().any(|task| task.task_id == order.id))
            .collect();
        self.save(&mut saved, state);
    }

    /// Orders that reached this device after the start, as its own rows do after a reinstall.
    fn take_in_late(&self, chats: &[Chat]) {
        let Some((rows, default_harness)) = self.inner.rows.get() else { return };
        let known = |id: &str| lock(&self.inner.state).tasks.iter().any(|task| task.task_id == id);
        if !chats.iter().filter_map(|chat| chat.order.as_ref()).any(|order| holds(order) && !known(&order.id)) {
            return;
        }
        // (Read again under the lock: `chats` may be from before a task was taken back.)
        let mut saved = lock(&self.inner.saved);
        let mut late = orders_of(rows, *default_harness, |order| holds(order) && !known(&order.id));
        if late.is_empty() {
            return;
        }
        nobody_blocks(&mut late);
        for task in &late {
            saved.orders.insert(task.child_chat_id.clone(), task.order());
        }
        let mut state = lock(&self.inner.state);
        state.tasks.extend(late);
        state.tasks.sort_by_key(|task| task.created_at);
        drop(state);
        drop(saved);
        self.inner.changed.send_modify(|n| *n += 1);
    }

    fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let mut saved = lock(&self.inner.saved);
        let (out, state) = {
            let mut state = lock(&self.inner.state);
            let out = change(&mut state);
            prune(&mut state);
            (out, state.clone())
        };
        self.save(&mut saved, state);
        drop(saved);
        self.inner.changed.send_modify(|n| *n += 1);
        out
    }

    fn save(&self, saved: &mut Saved, mut state: State) {
        if let Some((rows, _)) = self.inner.rows.get() {
            let last: HashMap<&str, &DelegatedTask> =
                state.tasks.iter().map(|task| (task.child_chat_id.as_str(), task)).collect();
            let mut changed: Vec<(String, String, Option<Order>)> = last
                .iter()
                .map(|(chat, task)| (*chat, task.order()))
                .filter(|(chat, order)| saved.orders.get(*chat) != Some(order))
                .map(|(chat, order)| (chat.to_owned(), order.by.clone(), Some(order)))
                .collect();
            // What still held its lead was taken back; the rest only grew old, and its row keeps it.
            let gone: Vec<(String, Order)> =
                saved.orders.iter().filter(|(chat, _)| !last.contains_key(chat.as_str())).map(|(c, o)| (c.clone(), o.clone())).collect();
            for (chat, order) in gone {
                saved.orders.remove(&chat);
                if holds(&order) {
                    changed.push((chat, order.by, None));
                }
            }
            if !changed.is_empty() {
                let landed = rows.set_chat_orders(&changed);
                for ((chat, _, order), landed) in changed.into_iter().zip(landed) {
                    match order.filter(|_| landed) {
                        Some(order) => saved.orders.insert(chat, order),
                        None => saved.orders.remove(&chat),
                    };
                }
            }
            let (on_rows, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut state.tasks)
                .into_iter()
                .partition(|task| saved.orders.get(&task.child_chat_id).is_some_and(|order| order.id == task.task_id));
            state.tasks = rest;
            state.results = on_rows.into_iter().filter_map(|task| Some((task.task_id, task.result?))).collect();
        }
        let written = serde_json::to_vec(&state).map_err(std::io::Error::other).and_then(|bytes| {
            if bytes == saved.file {
                return Ok(());
            }
            let tmp = self.inner.path.with_extension("json.tmp");
            std::fs::write(&tmp, &bytes)?;
            std::fs::rename(&tmp, &self.inner.path)?;
            saved.file = bytes;
            Ok(())
        });
        if let Err(error) = written {
            tracing::error!(%error, "delegated tasks weren't saved");
        }
    }

    fn update_task<T>(&self, task_id: &str, change: impl FnOnce(&mut DelegatedTask) -> T) -> Option<T> {
        self.update(|state| {
            let task = state.tasks.iter_mut().find(|t| t.task_id == task_id)?;
            task.updated_at = Utc::now();
            Some(change(task))
        })
    }

    pub fn register(&self, new: NewTask) -> Result<DelegatedTask, String> {
        self.update(|state| {
            let turn = (new.parent_chat_id.clone(), new.parent_turn_id.clone());
            if state.stopped.contains(&turn) {
                return Err("This turn was stopped: it starts no more work".to_owned());
            }
            let now = Utc::now();
            for old in state.tasks.iter_mut().filter(|t| {
                t.parent_chat_id == new.parent_chat_id && t.child_chat_id == new.child_chat_id && t.holds_parent()
            }) {
                old.delivery_state = DeliveryState::Disposed;
                old.updated_at = now;
                if !old.status.is_settled() {
                    old.status = DelegatedStatus::Cancelled;
                    old.settled_at = Some(now);
                }
            }
            let task = DelegatedTask {
                task_id: uuid::Uuid::new_v4().to_string(),
                parent_chat_id: new.parent_chat_id,
                parent_turn_id: new.parent_turn_id,
                child_chat_id: new.child_chat_id,
                target_device_id: new.target_device_id,
                message_id: new.message_id,
                harness: new.harness,
                model: new.model,
                title: new.title,
                mode: new.mode,
                status: DelegatedStatus::Queued,
                completion_wake: new.completion_wake,
                delivery_state: DeliveryState::Pending,
                delivery_message_id: None,
                baseline: new.baseline,
                saw_active: false,
                created_at: now,
                updated_at: now,
                settled_at: None,
                result: None,
                input: None,
                work: None,
            };
            state.tasks.push(task.clone());
            Ok(task)
        })
    }

    /// Records a thread the person handed to `new.parent_chat_id`, once.
    fn take_in(&self, new: NewTask) {
        let taken = {
            let state = lock(&self.inner.state);
            state.handed.contains(&new.message_id) || state.tasks.iter().any(|t| t.parent_turn_id == new.parent_turn_id)
        };
        if !taken && let Err(error) = self.register(new) {
            tracing::warn!(%error, "a thread handed over was not taken in");
        }
    }

    pub fn of_parent(&self, parent: &str) -> Vec<DelegatedTask> {
        lock(&self.inner.state)
            .tasks
            .iter()
            .filter(|t| t.parent_chat_id == parent)
            .cloned()
            .collect()
    }

    pub fn views(&self, parent: &str, sessions: impl FnOnce() -> Vec<Session>) -> Vec<DelegatedTaskView> {
        let now = Utc::now();
        let stopped = lock(&self.inner.state).stopped.clone();
        let tasks = self.of_parent(parent);
        let sessions = if tasks.iter().any(DelegatedTask::is_open) { sessions() } else { Vec::new() };
        tasks
            .into_iter()
            .map(|task| DelegatedTaskView {
                cohort: if stopped.contains(&(task.parent_chat_id.clone(), task.parent_turn_id.clone())) {
                    CohortDisposition::Stopped
                } else {
                    CohortDisposition::Open
                },
                unreachable: task.is_open()
                    && task.status != DelegatedStatus::Queued
                    && row_of(&sessions, &task)
                        .is_none_or(|row| zeron_proto::view::session_stale(row, now)),
                task,
            })
            .collect()
    }

    fn owned(&self, parent: &str, task_id: &str) -> Option<DelegatedTask> {
        self.of_parent(parent).into_iter().find(|t| t.task_id == task_id)
    }

    pub fn cancel(&self, parent: &str, task_id: &str) -> Option<DelegatedTask> {
        self.owned(parent, task_id)?;
        self.update_task(task_id, |task| {
            let before = task.clone();
            if !task.status.is_settled() {
                task.status = DelegatedStatus::Cancelled;
                task.settled_at = Some(Utc::now());
            }
            task.delivery_state = DeliveryState::Acknowledged;
            before
        })
    }

    pub fn discard(&self, parent: &str, task_id: &str) -> bool {
        self.owned(parent, task_id).is_some()
            && self.update(|state| {
                let before = state.tasks.len();
                state.tasks.retain(|t| t.task_id != task_id);
                state.tasks.len() != before
            })
    }

    pub fn make_async(&self, parent: &str, task_id: &str) -> bool {
        self.owned(parent, task_id).is_some()
            && self
                .update_task(task_id, |task| task.mode = DelegationMode::Async)
                .is_some()
    }

    pub fn acknowledge(&self, parent: &str, task_id: &str, status: Option<DelegatedStatus>) -> bool {
        self.owned(parent, task_id).is_some()
            && self
                .update_task(task_id, |task| {
                    if !task.status.is_settled() {
                        task.status = status.filter(|s| s.is_settled()).unwrap_or(DelegatedStatus::Completed);
                        task.settled_at = Some(Utc::now());
                    }
                    if task.delivery_state == DeliveryState::Pending {
                        task.delivery_state = DeliveryState::Acknowledged;
                    }
                })
                .is_some()
    }

    pub fn stop_parent(&self, parent: &str, current_turn: Option<&str>) -> Vec<DelegatedTask> {
        let held = current_turn.is_some()
            || lock(&self.inner.state)
                .tasks
                .iter()
                .any(|t| t.parent_chat_id == parent && t.holds_parent());
        self.forget_commands(parent);
        if !held {
            return Vec::new();
        }
        self.update(|state| {
            let now = Utc::now();
            let mut turns: HashSet<String> = current_turn.map(str::to_owned).into_iter().collect();
            let mut open = Vec::new();
            for task in state
                .tasks
                .iter_mut()
                .filter(|t| t.parent_chat_id == parent && t.holds_parent())
            {
                turns.insert(task.parent_turn_id.clone());
                if task.is_open() {
                    open.push(task.clone());
                    task.status = DelegatedStatus::Cancelled;
                    task.settled_at = Some(now);
                }
                task.delivery_state = DeliveryState::Disposed;
                task.updated_at = now;
            }
            for turn in turns {
                let key = (parent.to_owned(), turn);
                if !state.stopped.contains(&key) {
                    state.stopped.push(key);
                }
            }
            open
        })
    }

    pub fn waiting_on(&self, parent: &str, stopped_at: Option<DateTime<Utc>>) -> Option<Vec<WaitingOn>> {
        let state = lock(&self.inner.state);
        let held: Vec<&DelegatedTask> = state
            .tasks
            .iter()
            .filter(|t| t.parent_chat_id == parent && t.holds_parent() && !settled_by(t, stopped_at))
            .collect();
        let commands: Vec<&CommandWait> = state
            .commands
            .iter()
            .filter(|w| w.chat_id == parent && !w.settled_by(stopped_at))
            .collect();
        if held.is_empty() && commands.is_empty() {
            return None;
        }
        Some(
            held.into_iter()
                .filter(|t| t.is_open())
                .map(|t| WaitingOn {
                    id: t.task_id.clone(),
                    kind: WaitingKind::SubagentChat,
                    label: t.title.clone(),
                    child_chat_id: Some(t.child_chat_id.clone()),
                    device_id: Some(t.target_device_id.clone()),
                    harness: Some(t.harness),
                    started_at: Some(t.created_at),
                })
                .chain(commands.into_iter().filter(|w| w.end.is_none()).map(CommandWait::waiting_on))
                .collect(),
        )
    }

    fn parents(&self) -> HashSet<String> {
        let state = lock(&self.inner.state);
        let tasks = state.tasks.iter().filter(|t| t.holds_parent()).map(|t| &t.parent_chat_id);
        tasks.chain(state.commands.iter().map(|w| &w.chat_id)).cloned().collect()
    }

    fn held(&self) -> Vec<DelegatedTask> {
        lock(&self.inner.state)
            .tasks
            .iter()
            .filter(|t| t.holds_parent())
            .cloned()
            .collect()
    }

    pub fn parents_expecting(&self, now: DateTime<Utc>) -> usize {
        let last_live = lock(&self.inner.last_live);
        let fresh = |id: &str, at: DateTime<Utc>| {
            now - last_live.get(id).map_or(at, |seen| at.max(*seen)) < HOLDS_MACHINE
        };
        let state = lock(&self.inner.state);
        let tasks = state
            .tasks
            .iter()
            .filter(|t| t.holds_parent() && fresh(&t.task_id, t.updated_at))
            .map(|t| t.parent_chat_id.as_str());
        let commands = state
            .commands
            .iter()
            .filter(|w| fresh(&w.id, w.end.as_ref().map_or(w.started_at, |end| end.at)))
            .map(|w| w.chat_id.as_str());
        tasks
            .chain(commands)
            .collect::<HashSet<_>>()
            .len()
    }
}

/// The call that waited for a task ended with the engine it ran in.
fn nobody_blocks(tasks: &mut [DelegatedTask]) {
    for task in tasks.iter_mut().filter(|task| task.is_open()) {
        task.mode = DelegationMode::Async;
    }
}

fn holds(order: &Order) -> bool {
    matches!(order.delivery, DeliveryState::Pending | DeliveryState::Delivered)
}

/// The tasks on the rows that a chat of this device gave.
fn orders_of(rows: &WorkspaceHost, default_harness: HarnessId, wanted: impl Fn(&Order) -> bool) -> Vec<DelegatedTask> {
    let chats = rows.read_chats().unwrap_or_default();
    let here: HashSet<&str> =
        chats.iter().filter(|chat| chat.device_id == rows.device_id()).map(|chat| chat.id.as_str()).collect();
    chats
        .iter()
        .filter(|chat| chat.order.as_ref().is_some_and(|order| here.contains(order.by.as_str()) && wanted(order)))
        .filter_map(|chat| DelegatedTask::of(chat, default_harness))
        .collect()
}

fn prune(state: &mut State) {
    let cutoff = Utc::now() - KEEP_SETTLED;
    state.tasks.retain(|t| t.holds_parent() || t.updated_at > cutoff);
    let mut kept: HashMap<String, usize> = HashMap::new();
    let mut keep: Vec<bool> = state
        .tasks
        .iter()
        .rev()
        .map(|t| {
            let n = kept.entry(t.parent_chat_id.clone()).or_default();
            *n += 1;
            t.holds_parent() || *n <= KEEP_PER_PARENT
        })
        .collect();
    keep.reverse();
    let mut keep = keep.into_iter();
    state.tasks.retain(|_| keep.next().unwrap_or(true));
    let len = state.stopped.len();
    if len > 500 {
        state.stopped.drain(..len - 500);
    }
}

fn row_of<'a>(sessions: &'a [Session], task: &DelegatedTask) -> Option<&'a Session> {
    sessions
        .iter()
        .find(|s| s.chat_id == task.child_chat_id && s.device_id == task.target_device_id)
}

pub fn baseline_of(sessions: &[Session], chat: &Chat) -> DelegationBaseline {
    sessions
        .iter()
        .find(|s| s.chat_id == chat.id && s.device_id == chat.device_id)
        .map(|s| DelegationBaseline {
            last_completed_turn: s.last_completed_turn.clone(),
            last_outcome_at: s.last_turn_outcome.map(|o| o.finished_at),
        })
        .unwrap_or_default()
}

fn evidence(task: &DelegatedTask, row: Option<&Session>, now: DateTime<Utc>) -> Option<DelegatedStatus> {
    let row = row?;
    if zeron_proto::view::session_stale(row, now) {
        return None;
    }
    let outcome = row
        .last_turn_outcome
        .filter(|o| task.baseline.last_outcome_at != Some(o.finished_at));
    match row.status {
        SessionStatus::Working => Some(DelegatedStatus::Running),
        SessionStatus::AwaitingInput => Some(DelegatedStatus::AwaitingInput),
        SessionStatus::Errored => (outcome.is_some() || task.saw_active).then_some(DelegatedStatus::Failed),
        SessionStatus::Idle if row.waiting.is_some() => zeron_proto::view::waiting(Some(row), now)
            .is_some()
            .then_some(DelegatedStatus::Running),
        SessionStatus::Idle => {
            if row.last_completed_turn.is_some() && row.last_completed_turn != task.baseline.last_completed_turn {
                return Some(DelegatedStatus::Completed);
            }
            let outcome = outcome?;
            match outcome.status {
                DoneStatus::Interrupted if outcome.resumes => None,
                DoneStatus::Interrupted => Some(DelegatedStatus::Cancelled),
                DoneStatus::Errored => Some(DelegatedStatus::Failed),
                DoneStatus::Completed => None,
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Supervisor {
    pub(crate) tasks: Delegations,
    pub(crate) sessions: SessionsEngine,
    pub(crate) doc_host: DocHost,
    pub(crate) workspace: WorkspaceHost,
}

impl Supervisor {
    pub(crate) fn spawn(self) {
        let host = self.doc_host.clone();
        host.spawn_worker(self.run());
    }

    async fn run(self) {
        let mut rows = self.workspace.merged_sessions_watch(self.sessions.watch_sessions());
        let mut chats = self.workspace.watch_chats();
        let mut changed = self.tasks.inner.changed.subscribe();
        let mut wake = zeron_sync::wake::subscribe();
        let mut known: HashSet<String> = HashSet::new();
        self.redeliver().await;
        for review in self.doc_host.reviews_under_way() {
            if let Err(error) = self.tasks.register(review) {
                tracing::warn!(%error, "a review under way was not recorded as a task");
            }
        }
        loop {
            let sessions = rows.borrow_and_update().clone();
            let chat_rows = chats.borrow_and_update().clone();
            changed.borrow_and_update();
            let next = self.look(&sessions, &chat_rows).await;
            let parents = self.tasks.parents();
            for parent in known.union(&parents) {
                self.sessions.refresh_delegated(parent);
            }
            known = parents;
            let beat_in = self
                .sessions
                .heartbeat_and_next_in(known.iter().map(String::as_str));
            let wake_in = match (next, beat_in) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let tick = async {
                match wake_in {
                    None => std::future::pending().await,
                    Some(delay) => tokio::time::sleep(delay).await,
                }
            };
            tokio::select! {
                changed = rows.changed() => if changed.is_err() { return },
                changed = chats.changed() => if changed.is_err() { return },
                changed = changed.changed() => if changed.is_err() { return },
                _ = wake.recv(), if !known.is_empty() => {}
                () = tick => {}
            }
        }
    }

    async fn redeliver(&self) {
        for task in self.tasks.held() {
            let Some(message) = task
                .delivery_message_id
                .clone()
                .filter(|_| task.delivery_state == DeliveryState::Delivered)
            else {
                continue;
            };
            let there = self.wake_landed(&task.parent_chat_id, &message);
            self.tasks.update_task(&task.task_id, |task| {
                task.delivery_state = if there {
                    DeliveryState::Acknowledged
                } else {
                    DeliveryState::Pending
                };
            });
        }
        self.redeliver_commands();
    }

    fn wake_landed(&self, parent: &str, message_id: &str) -> bool {
        self.doc_host
            .open_to_read(parent)
            .ok()
            .and_then(|handle| handle.doc().read_entries_shared().ok())
            .is_some_and(|entries| entries.iter().any(|e| e.id == message_id))
    }

    async fn look(&self, sessions: &[Session], chats: &[Chat]) -> Option<Duration> {
        let now = Utc::now();
        let mut next: Option<Duration> = None;
        self.doc_host.adopt_handed(chats).await;
        for child in chats.iter().filter(|c| c.delegation.as_ref().is_some_and(|d| d.handed)) {
            if let Some(task) = self.doc_host.handed_task(child, chats)
                && child.order.as_ref().is_none_or(|order| order.turn != task.parent_turn_id)
            {
                self.tasks.take_in(task);
            }
        }
        self.tasks.take_in_late(chats);
        let owners = chats.iter().filter_map(|chat| {
            chat.delegation
                .as_ref()
                .filter(|d| d.is_running() && !d.cancel_requested)
                .map(|d| d.delegated_by_chat_id.clone())
        });
        let parents: HashSet<String> = self.tasks.parents().into_iter().chain(owners).collect();
        for parent in parents {
            let archived = chats.iter().find(|c| c.id == parent).is_some_and(|c| c.archived);
            if archived || self.workspace.chat_deleted(&parent) {
                self.stop(&parent, None);
            }
        }
        for task in self.tasks.held().into_iter().filter(DelegatedTask::is_open) {
            let child = chats.iter().find(|c| c.id == task.child_chat_id);
            let gone = match child {
                Some(child) if child.archived => Some("The person archived this chat."),
                Some(child) if child.left_its_step() => Some(TAKEN_OVER),
                None if self.workspace.chat_deleted(&task.child_chat_id) => Some("This chat was deleted."),
                _ => None,
            };
            if let Some(why) = gone {
                self.settle(&task.task_id, DelegatedStatus::Cancelled, Some(why.to_owned()));
                continue;
            }
            let device = child
                .map(|c| c.device_id.clone())
                .filter(|device| *device != task.target_device_id);
            if let Some(device) = device {
                self.tasks.update_task(&task.task_id, |task| task.target_device_id = device);
                continue;
            }
            let seen = evidence(&task, row_of(sessions, &task), now);
            // A child with a delegation record of its own also waits on its
            // background work and its children, and settles a turn its engine lost.
            let status = match child.and_then(|c| c.delegation.as_ref()) {
                Some(record) if record.is_running() => seen.map(|s| {
                    if s.is_settled() {
                        DelegatedStatus::Running
                    } else {
                        s
                    }
                }),
                Some(record)
                    if record.anchor == task.message_id
                        && !seen.is_some_and(DelegatedStatus::is_settled) =>
                {
                    Some(match record.status {
                        zeron_proto::DelegationStatus::Completed => DelegatedStatus::Completed,
                        zeron_proto::DelegationStatus::Failed => DelegatedStatus::Failed,
                        _ => DelegatedStatus::Cancelled,
                    })
                }
                _ => seen,
            };
            let Some(status) = status else {
                continue;
            };
            if status.is_settled() {
                self.finalize(task, status);
                continue;
            }
            lock(&self.tasks.inner.last_live).insert(task.task_id.clone(), now);
            if status != task.status || (!task.saw_active && status == DelegatedStatus::Running) {
                self.tasks.update_task(&task.task_id, |task| {
                    task.status = status;
                    task.saw_active = true;
                    if status != DelegatedStatus::AwaitingInput {
                        task.input = None;
                    }
                });
                if status != DelegatedStatus::AwaitingInput {
                    lock(&self.tasks.inner.asked).remove(&task.task_id);
                }
            }
            if status == DelegatedStatus::AwaitingInput && !self.note_question(&task) {
                next = Some(QUESTION_RETRY);
            }
        }
        let open_ids: HashSet<String> = self
            .tasks
            .held()
            .into_iter()
            .filter(DelegatedTask::is_open)
            .map(|t| t.task_id)
            .chain(lock(&self.tasks.inner.state).commands.iter().map(|w| w.id.clone()))
            .collect();
        lock(&self.tasks.inner.last_live).retain(|id, _| open_ids.contains(id));
        for parent in self.tasks.parents() {
            for due in [self.wake(&parent), self.wake_for_commands(&parent)].into_iter().flatten() {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
        }
        self.follow_access(chats);
        if let Some(at) = self.doc_host.offer_finish_wakes(sessions, chats) {
            let delay = (at - now).to_std().unwrap_or_default();
            next = Some(next.map_or(delay, |n| n.min(delay)));
        }
        if self
            .doc_host
            .offer_remote_watch_wakes(sessions, chats, &self.tasks.inner.watch_woken)
        {
            next = Some(next.map_or(QUESTION_RETRY, |n| n.min(QUESTION_RETRY)));
        }
        self.doc_host.follow_shown_pages(chats);
        next
    }

    /// Access raised from another device arrives as a synced config: the
    /// raise reaches the run here, as it does when made on this device.
    fn follow_access(&self, chats: &[Chat]) {
        let here = self.doc_host.device_id();
        let mut seen = lock(&self.tasks.inner.seen_access);
        for chat in chats.iter().filter(|chat| chat.device_id == here) {
            let Some(access) = chat.config.as_ref().map(|config| config.access) else {
                continue;
            };
            if seen.insert(chat.id.clone(), access).is_some_and(|before| access > before) {
                self.sessions.raise_run_access(&chat.id, access);
            }
        }
    }

    fn stop(&self, parent: &str, current_turn: Option<&str>) {
        let tasks = self.tasks.stop_parent(parent, current_turn);
        for child in self.doc_host.children_to_stop(parent, tasks.into_iter().map(|t| t.child_chat_id)) {
            interrupt(&self.doc_host, &child);
        }
    }

    fn settle(&self, task_id: &str, status: DelegatedStatus, result: Option<String>) {
        lock(&self.tasks.inner.asked).remove(task_id);
        self.tasks.update_task(task_id, |task| {
            if task.status.is_settled() {
                return;
            }
            task.status = status;
            task.settled_at = Some(Utc::now());
            task.result = result;
            task.input = None;
        });
    }

    fn finalize(&self, task: DelegatedTask, status: DelegatedStatus) {
        if !lock(&self.tasks.inner.finalizing).insert(task.task_id.clone()) {
            return;
        }
        let this = self.clone();
        self.doc_host.spawn_worker(async move {
            let local = task.target_device_id == this.doc_host.device_id();
            let timing = this.tasks.timing();
            let limit = if local { timing.reply_local } else { timing.reply_remote };
            let deadline = tokio::time::Instant::now() + limit;
            let mut pause = Duration::from_millis(50);
            let reply = loop {
                let read = read_reply(&this.doc_host, &task);
                match read {
                    Reply::Said(text) => break Some(text),
                    Reply::Nothing if status != DelegatedStatus::Completed => break None,
                    _ if tokio::time::Instant::now() + pause >= deadline => {
                        if matches!(read, Reply::NotSent) && local {
                            this.rebase(&task);
                            lock(&this.tasks.inner.finalizing).remove(&task.task_id);
                            return;
                        }
                        break None;
                    }
                    _ => {}
                }
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(15));
            };
            let fetch = lock(&this.tasks.inner.work_back).clone();
            let work = match fetch {
                Some(fetch) if !local => fetch(task.child_chat_id.clone()).await,
                _ => None,
            };
            if work.is_some() {
                this.tasks.update_task(&task.task_id, |task| task.work = work);
            }
            this.settle(&task.task_id, status, reply);
            lock(&this.tasks.inner.finalizing).remove(&task.task_id);
        });
    }

    fn rebase(&self, task: &DelegatedTask) {
        let sessions = self.workspace.merged_sessions(&self.sessions.watch_sessions());
        let baseline = row_of(&sessions, task).map(|s| DelegationBaseline {
            last_completed_turn: s.last_completed_turn.clone(),
            last_outcome_at: s.last_turn_outcome.map(|o| o.finished_at),
        });
        if let Some(baseline) = baseline {
            self.tasks.update_task(&task.task_id, |task| {
                task.baseline = baseline;
                task.saw_active = false;
            });
        }
    }

    fn note_question(&self, task: &DelegatedTask) -> bool {
        let Some((request_id, questions)) = open_question(&self.doc_host, &task.child_chat_id) else {
            return false;
        };
        if zeron_proto::is_approval(&questions) || questions.iter().any(zeron_proto::UserInputQuestion::is_computer) {
            return true;
        }
        if task.input.as_ref().is_some_and(|input| input.request_id == request_id) {
            return true;
        }
        lock(&self.tasks.inner.asked).insert(task.task_id.clone(), tokio::time::Instant::now());
        self.tasks.update_task(&task.task_id, |task| {
            task.input = Some(DelegatedInput {
                request_id,
                message_id: None,
            });
        });
        true
    }

    /// Refused with when to look again, if that is known.
    fn free_to_wake(&self, parent: &str) -> Result<(), Option<Duration>> {
        if self.sessions.turn_in_flight(parent) || lock(&self.tasks.inner.waking).contains(parent) {
            return Err(None);
        }
        let now = tokio::time::Instant::now();
        match lock(&self.tasks.inner.backoff).get(parent) {
            Some((_, at)) if *at > now => Err(Some(*at - now)),
            _ => Ok(()),
        }
    }

    fn wake(&self, parent: &str) -> Option<Duration> {
        if let Err(due) = self.free_to_wake(parent) {
            return due;
        }
        let timing = self.tasks.timing();
        for task in self.tasks.held().into_iter().filter(|t| {
            t.parent_chat_id == parent
                && t.status.is_settled()
                && t.delivery_state == DeliveryState::Pending
                && self.doc_host.step_marked(&t.child_chat_id)
        }) {
            self.tasks.update_task(&task.task_id, |task| {
                task.delivery_state = DeliveryState::Disposed
            });
        }
        let held: Vec<DelegatedTask> = self
            .tasks
            .held()
            .into_iter()
            .filter(|t| t.parent_chat_id == parent)
            .collect();
        let open_turns: HashSet<&str> = held
            .iter()
            .filter(|t| t.is_open())
            .map(|t| t.parent_turn_id.as_str())
            .collect();
        let results: Vec<DelegatedTask> = held
            .iter()
            .filter(|t| t.status.is_settled() && t.delivery_state == DeliveryState::Pending)
            .filter(|t| {
                t.completion_wake == CompletionWake::Always || !open_turns.contains(t.parent_turn_id.as_str())
            })
            .cloned()
            .collect();
        // A result already back when the person pressed Stop would undo it: it goes with the next one, or after their next turn.
        let stopped_at = self.sessions.stopped_at(parent);
        if results.iter().any(|t| !settled_by(t, stopped_at)) {
            let latest = results.iter().map(|t| t.settled_at.unwrap_or(t.updated_at)).max();
            let since = latest.map_or(timing.coalesce, |at| (Utc::now() - at).to_std().unwrap_or_default());
            if since < timing.coalesce {
                return Some(timing.coalesce - since);
            }
            self.deliver(parent, WakeKind::Results, results, held);
            return None;
        }
        let mut due: Option<Duration> = None;
        let asked = lock(&self.tasks.inner.asked).clone();
        let questions: Vec<DelegatedTask> = held
            .iter()
            .filter(|t| t.is_open() && t.input.as_ref().is_some_and(|i| i.message_id.is_none()))
            .filter(|t| match asked.get(&t.task_id) {
                Some(at) if at.elapsed() < timing.question_grace => {
                    let left = timing.question_grace - at.elapsed();
                    due = Some(due.map_or(left, |d| d.min(left)));
                    false
                }
                _ => true,
            })
            .cloned()
            .collect();
        if !questions.is_empty() {
            self.deliver(parent, WakeKind::Question, questions, held);
            return None;
        }
        due
    }

    fn deliver(&self, parent: &str, kind: WakeKind, tasks: Vec<DelegatedTask>, held: Vec<DelegatedTask>) {
        lock(&self.tasks.inner.waking).insert(parent.to_owned());
        let message_id = format!("{WAKE_ROW}{}", uuid::Uuid::new_v4());
        let told: HashSet<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
        let open: Vec<&DelegatedTask> = held
            .iter()
            .filter(|t| t.is_open() && (kind == WakeKind::Question || !told.contains(t.task_id.as_str())))
            .collect();
        let notice = WakeNotice {
            kind,
            tasks: tasks.iter().map(wake_item).collect(),
            open: open.len(),
        };
        let body = match kind {
            WakeKind::Results => {
                let settled: Vec<(String, DelegatedStatus)> = tasks
                    .iter()
                    .map(|t| (t.child_chat_id.clone(), t.status))
                    .collect();
                let mut body = results_body(&tasks, &open);
                if let Some(moved) = self.doc_host.substitution_notes(&settled) {
                    body = format!("{moved}\n\n{body}");
                }
                if let Some(notes) = self.doc_host.handback_notes(&settled) {
                    body.push_str("\n\n");
                    body.push_str(&notes);
                }
                body
            }
            WakeKind::Question => questions_body(&self.doc_host, &tasks),
        };
        let text = delegation::wake_message(&notice, &body);
        let dividers = match kind {
            WakeKind::Results => self.doc_host.tandem_backs(parent, &tasks),
            WakeKind::Question => Vec::new(),
        };
        for task in &tasks {
            self.tasks.update_task(&task.task_id, |task| match kind {
                WakeKind::Results => {
                    task.delivery_state = DeliveryState::Delivered;
                    task.delivery_message_id = Some(message_id.clone());
                }
                WakeKind::Question => {
                    if let Some(input) = task.input.as_mut() {
                        input.message_id = Some(message_id.clone());
                    }
                }
            });
        }
        let this = self.clone();
        let parent = parent.to_owned();
        self.doc_host.spawn_worker(async move {
            let sent = this.send_wake(&parent, &message_id, &text, &dividers).await;
            for task in &tasks {
                this.tasks.update_task(&task.task_id, |task| match kind {
                    WakeKind::Results if task.delivery_state != DeliveryState::Delivered => {}
                    WakeKind::Results if sent => task.delivery_state = DeliveryState::Acknowledged,
                    WakeKind::Results => {
                        task.delivery_state = DeliveryState::Pending;
                        task.delivery_message_id = None;
                    }
                    WakeKind::Question => {
                        if !sent && let Some(input) = task.input.as_mut() {
                            input.message_id = None;
                        }
                    }
                });
            }
            lock(&this.tasks.inner.waking).remove(&parent);
            this.tasks.inner.changed.send_modify(|n| *n += 1);
        });
    }

    /// False means it is still owed.
    async fn send_wake(
        &self,
        parent: &str,
        message_id: &str,
        text: &str,
        dividers: &[zeron_proto::tandem::TandemRecord],
    ) -> bool {
        let sent = match self.doc_host.post_between_turns(parent, message_id, text, dividers).await {
            Ok(true) => true,
            Ok(false) => {
                let mut backoff = lock(&self.tasks.inner.backoff);
                let tries = backoff.get(parent).map_or(0, |(tries, _)| *tries);
                let next = tokio::time::Instant::now() + self.tasks.timing().tick;
                backoff.insert(parent.to_owned(), (tries, next));
                false
            }
            Err(error) => {
                tracing::warn!(chat = %parent, %error, "delegated results weren't delivered");
                let mut backoff = lock(&self.tasks.inner.backoff);
                let tries = backoff.get(parent).map_or(1, |(tries, _)| tries + 1);
                let wait = Duration::from_secs(2u64 << tries.min(7));
                backoff.insert(parent.to_owned(), (tries, tokio::time::Instant::now() + wait));
                tries >= MAX_WAKE_TRIES
            }
        };
        if sent {
            lock(&self.tasks.inner.backoff).remove(parent);
        }
        sent
    }
}

fn settled_by(task: &DelegatedTask, at: Option<DateTime<Utc>>) -> bool {
    at.zip(task.settled_at).is_some_and(|(at, settled)| settled <= at)
}

/// Stop a child for good, wherever it runs.
pub(crate) fn interrupt(doc_host: &DocHost, child: &str) {
    let owner = doc_host
        .workspace()
        .and_then(|workspace| workspace.chat(child).ok().flatten())
        .filter(|chat| chat.device_id == doc_host.device_id())
        .and_then(|chat| chat.delegation.filter(|d| d.is_running()))
        .map(|d| d.delegated_by_chat_id);
    if let Some(owner) = owner {
        let (host, child) = (doc_host.clone(), child.to_owned());
        doc_host.spawn_worker(async move {
            if let Err(error) = host.task_cancel(&owner, &child).await {
                tracing::warn!(chat = %child, %error, "a delegated chat couldn't be stopped");
            }
        });
        return;
    }
    if let Err(error) = doc_host.queue_command(child, SessionCommandPayload::Interrupt { teardown: true }) {
        tracing::warn!(chat = %child, %error, "a delegated chat couldn't be stopped");
    }
}

fn wake_item(task: &DelegatedTask) -> WakeItem {
    WakeItem {
        task_id: task.task_id.clone(),
        chat_id: task.child_chat_id.clone(),
        device_id: task.target_device_id.clone(),
        title: task.title.clone(),
        harness: task.harness,
        status: task.status,
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn results_body(tasks: &[DelegatedTask], open: &[&DelegatedTask]) -> String {
    let mut body = format!(
        "{} you delegated settled. This is Zeron, not the person: nobody wrote this message. \
         Each result below is the child chat's own final reply, quoted.\n",
        plural(tasks.len(), "task", "tasks")
    );
    for task in tasks {
        let status = match task.status {
            DelegatedStatus::Failed => "failed",
            DelegatedStatus::Cancelled => "stopped before it finished",
            _ => "completed",
        };
        body.push_str(&format!(
            "\n<result task=\"{}\" chat=\"{}\" status=\"{status}\" title=\"{}\">\n",
            task.task_id,
            task.child_chat_id,
            delegation::quoted_result(&task.title).replace('"', "'"),
        ));
        match task.result.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            Some(result) => body.push_str(&delegation::quoted_result(&clip(result))),
            None => body.push_str("(No reply could be read. Use read_thread on that chat.)"),
        }
        body.push_str("\n</result>\n");
        match task.work.as_ref().map(|work| (work.branch.as_deref(), work.error.as_deref())) {
            Some((Some(branch), _)) => body.push_str(&format!(
                "Zeron brought that chat's work back as branch `{branch}` in this chat's repository: not merged, not checked out.\n"
            )),
            Some((None, Some(error))) => body.push_str(&format!(
                "Zeron could not bring that chat's work back: {error} Call fetch_work with that chat to try again.\n"
            )),
            _ => {}
        }
    }
    if open.is_empty() {
        body.push_str("\nNothing you delegated is still running. Carry on, and finish with your reply to the person.");
    } else {
        body.push_str(&format!(
            "\nStill running: {}. Carry on with what you have, or end your turn: you're woken when they settle.",
            open.iter()
                .map(|t| format!("{} ({})", delegation::quoted_result(&t.title), t.task_id))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    body
}

fn questions_body(doc_host: &DocHost, tasks: &[DelegatedTask]) -> String {
    let mut body = "A chat you delegated to asks something before it can go on. This is Zeron, not the person. \
                    Answer with respond_to_input if you can from what you know; if only the person can, ask them \
                    in your reply and end your turn (they may answer it in that chat themselves).\n"
        .to_owned();
    for task in tasks {
        let Some((request_id, questions)) = open_question(doc_host, &task.child_chat_id) else {
            continue;
        };
        body.push_str(&format!(
            "\n<result task=\"{}\" chat=\"{}\" request=\"{request_id}\" title=\"{}\">\n",
            task.task_id,
            task.child_chat_id,
            delegation::quoted_result(&task.title).replace('"', "'"),
        ));
        for q in questions {
            body.push_str(&format!("- [{}] {}", q.id, delegation::quoted_result(&q.question)));
            if !q.options.is_empty() {
                body.push_str(&format!(
                    " (options: {})",
                    delegation::quoted_result(&q.options.join(" | "))
                ));
            }
            body.push('\n');
        }
        body.push_str("</result>\n");
    }
    body
}

fn clip(text: &str) -> String {
    if text.chars().count() <= RESULT_LIMIT {
        return text.to_owned();
    }
    let head: String = text.chars().take(RESULT_LIMIT).collect();
    format!("{head}\n… (cut short: read_thread has the rest)")
}

enum Reply {
    NotSent,
    Writing,
    Nothing,
    Said(String),
}

fn read_reply(doc_host: &DocHost, task: &DelegatedTask) -> Reply {
    let Some(entries) = doc_host
        .open_to_read(&task.child_chat_id)
        .ok()
        .and_then(|handle| handle.doc().read_entries_shared().ok())
    else {
        return Reply::NotSent;
    };
    let Some(at) = entries.iter().position(|e| e.id == task.message_id) else {
        return Reply::NotSent;
    };
    let mut said = None;
    let mut wrote = false;
    for entry in entries[at + 1..].iter().filter(|e| e.role == MessageRole::Assistant) {
        if entry.status == Some(MessageStatus::Streaming) {
            return Reply::Writing;
        }
        wrote = true;
        let mut text: Vec<&str> = Vec::new();
        for part in &entry.parts {
            match part {
                MessagePart::Text { text: t, .. } => text.push(t),
                MessagePart::Error { message, .. } => text.push(message),
                MessagePart::Tool { .. } => text.clear(),
                _ => {}
            }
        }
        let text = text.join("\n\n").trim().to_owned();
        if !text.is_empty() {
            said = Some(text);
        }
    }
    match said {
        Some(text) => Reply::Said(text),
        None if wrote => Reply::Nothing,
        None => Reply::Writing,
    }
}

fn open_question(doc_host: &DocHost, chat: &str) -> Option<(String, Vec<zeron_proto::UserInputQuestion>)> {
    let entries = doc_host.open_to_read(chat).ok()?.doc().read_entries_shared().ok()?;
    entries.iter().rev().flat_map(|e| e.parts.iter().rev()).find_map(|part| match part {
        MessagePart::Input {
            request_id,
            questions,
            resolved: false,
            ..
        } => Some((request_id.clone(), questions.clone())),
        _ => None,
    })
}

pub(crate) fn current_turn(doc_host: &DocHost, chat: &str) -> String {
    doc_host
        .open_to_read(chat)
        .ok()
        .and_then(|handle| handle.doc().read_entries_shared().ok())
        .and_then(|entries| {
            entries
                .iter()
                .rev()
                .find(|e| e.role == MessageRole::User)
                .map(|e| e.id.clone())
        })
        .unwrap_or_else(|| "start".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Delegations) {
        let dir = tempfile::tempdir().unwrap();
        let store = Delegations::open(dir.path());
        (dir, store)
    }

    fn new_task(child: &str, turn: &str) -> NewTask {
        NewTask {
            parent_chat_id: "parent".into(),
            parent_turn_id: turn.into(),
            child_chat_id: child.into(),
            target_device_id: "mac".into(),
            message_id: format!("m-{child}"),
            harness: HarnessId::Codex,
            model: None,
            title: child.into(),
            mode: DelegationMode::Async,
            completion_wake: CompletionWake::Always,
            baseline: DelegationBaseline::default(),
        }
    }

    fn row(status: SessionStatus) -> Session {
        Session {
            last_turn_outcome: None,
            terminal_activity: None,
            last_completed_turn: None,
            chat_id: "a".into(),
            device_id: "mac".into(),
            status,
            started_at: None,
            updated_at: Utc::now(),
            running_subagents: 0,
            running_subagent_models: Vec::new(),
            held_by_subagents: false,
            compacting: false,
            compact_plan: None,
            compact_hold: None,
            background_tasks: Vec::new(),
            waiting: None,
            blocked_on_wait: false,
            goal: None,
        }
    }

    #[test]
    fn tasks_survive_a_restart_and_a_dead_wait_is_pushed() {
        let (dir, store) = store();
        let mut new = new_task("a", "t1");
        new.mode = DelegationMode::Wait;
        let task = store.register(new).unwrap();
        let reopened = Delegations::open(dir.path());
        let kept = reopened.of_parent("parent");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].task_id, task.task_id);
        assert_eq!(kept[0].mode, DelegationMode::Async);
        assert_eq!(reopened.waiting_on("parent", None).unwrap()[0].child_chat_id.as_deref(), Some("a"));
        assert!(reopened.waiting_on("other", None).is_none());
    }

    #[test]
    fn a_follow_up_supersedes_the_childs_open_task() {
        let (_dir, store) = store();
        let first = store.register(new_task("a", "t1")).unwrap();
        let second = store.register(new_task("a", "t2")).unwrap();
        let tasks = store.of_parent("parent");
        assert_eq!(tasks[0].task_id, first.task_id);
        assert_eq!(tasks[0].delivery_state, DeliveryState::Disposed);
        assert!(tasks[1].is_open() && tasks[1].task_id == second.task_id);
        assert_eq!(store.waiting_on("parent", None).unwrap().len(), 1);
    }

    #[test]
    fn a_stop_disposes_what_ran_and_whatever_that_turn_starts_next() {
        let (_dir, store) = store();
        store.register(new_task("a", "t1")).unwrap();
        let done = store.register(new_task("b", "t1")).unwrap();
        store.update_task(&done.task_id, |t| t.status = DelegatedStatus::Completed);
        let stopped = store.stop_parent("parent", Some("t1"));
        assert_eq!(stopped.len(), 1, "only what still ran is stopped");
        assert_eq!(stopped[0].child_chat_id, "a");
        assert!(store.waiting_on("parent", None).is_none(), "the finished one's result is disposed too");
        assert!(store.register(new_task("c", "t1")).is_err());
        store.register(new_task("c", "t2")).expect("the person's next turn starts work again");
        assert_eq!(store.views("parent", Vec::new)[0].cohort, CohortDisposition::Stopped);
        assert_eq!(store.views("parent", Vec::new)[2].cohort, CohortDisposition::Open);
    }

    #[test]
    fn only_the_parent_acts_on_its_tasks() {
        let (_dir, store) = store();
        let task = store.register(new_task("a", "t1")).unwrap();
        assert!(store.cancel("someone", &task.task_id).is_none());
        assert!(!store.acknowledge("someone", &task.task_id, None));
        assert!(!store.make_async("someone", &task.task_id));
        assert!(!store.discard("someone", &task.task_id));
        assert!(store.waiting_on("parent", None).is_some());
        assert!(store.cancel("parent", &task.task_id).is_some());
        assert!(store.waiting_on("parent", None).is_none());
    }

    #[test]
    fn a_quiet_device_is_never_a_failure() {
        let (_dir, store) = store();
        let mut task = store.register(new_task("a", "t1")).unwrap();
        task.saw_active = true;
        let now = Utc::now();
        assert_eq!(evidence(&task, None, now), None);
        let mut quiet = row(SessionStatus::Working);
        quiet.updated_at = now - chrono::Duration::hours(5);
        assert_eq!(evidence(&task, Some(&quiet), now), None);
        quiet.updated_at = now;
        assert_eq!(evidence(&task, Some(&quiet), now), Some(DelegatedStatus::Running));
    }

    #[test]
    fn a_task_settles_on_an_end_after_it_was_sent() {
        let (_dir, store) = store();
        let mut task = store.register(new_task("a", "t1")).unwrap();
        let now = Utc::now();
        task.baseline.last_completed_turn = Some("before".into());
        let mut idle = row(SessionStatus::Idle);
        idle.last_completed_turn = Some("before".into());
        assert_eq!(evidence(&task, Some(&idle), now), None, "the turn before isn't this one");
        idle.last_completed_turn = Some("after".into());
        assert_eq!(evidence(&task, Some(&idle), now), Some(DelegatedStatus::Completed));
        idle.last_completed_turn = Some("before".into());
        idle.waiting = Some(zeron_proto::SessionWaiting { since: now, on: vec![] });
        assert_eq!(evidence(&task, Some(&idle), now), Some(DelegatedStatus::Running));
        idle.waiting = None;
        idle.last_turn_outcome = Some(zeron_proto::NativeTurnOutcome {
            status: DoneStatus::Interrupted,
            finished_at: now,
            resumes: false,
        });
        assert_eq!(evidence(&task, Some(&idle), now), Some(DelegatedStatus::Cancelled));
        idle.last_turn_outcome.as_mut().unwrap().resumes = true;
        assert_eq!(evidence(&task, Some(&idle), now), None);
        idle.last_turn_outcome.as_mut().unwrap().resumes = false;
        task.baseline.last_outcome_at = Some(now);
        assert_eq!(evidence(&task, Some(&idle), now), None);
        let mut errored = row(SessionStatus::Errored);
        errored.last_turn_outcome = Some(zeron_proto::NativeTurnOutcome {
            status: DoneStatus::Errored,
            finished_at: now + chrono::Duration::seconds(1),
            resumes: false,
        });
        assert_eq!(evidence(&task, Some(&errored), now), Some(DelegatedStatus::Failed));
    }

    #[test]
    fn what_was_told_is_forgotten_in_time_and_what_holds_never() {
        let (_dir, store) = store();
        let told = store.register(new_task("a", "t1")).unwrap();
        store.register(new_task("b", "t1")).unwrap();
        store.update(|state| {
            for task in &mut state.tasks {
                task.updated_at = Utc::now() - chrono::Duration::days(30);
            }
            let task = state.tasks.iter_mut().find(|t| t.task_id == told.task_id).unwrap();
            task.delivery_state = DeliveryState::Acknowledged;
        });
        let kept = store.of_parent("parent");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].child_chat_id, "b");
    }

    #[test]
    fn parents_expecting_follows_live_child_evidence_past_thirty_minutes() {
        let (_dir, store) = store();
        let task = store.register(new_task("a", "t1")).unwrap();
        let now = Utc::now();
        store.update(|state| {
            state.tasks[0].updated_at = now - HOLDS_MACHINE - chrono::Duration::minutes(5);
        });
        assert_eq!(store.parents_expecting(now), 0);

        lock(&store.inner.last_live).insert(task.task_id.clone(), now - chrono::Duration::seconds(10));
        assert_eq!(store.parents_expecting(now), 1);

        lock(&store.inner.last_live).insert(
            task.task_id,
            now - HOLDS_MACHINE - chrono::Duration::seconds(1),
        );
        assert_eq!(store.parents_expecting(now), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn supervisor_heartbeats_waiting_parent_even_under_constant_session_churn() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble(
            dir.path(),
            Arc::new(crate::HarnessRegistry::new()),
            HarnessId::Mock,
            None,
        )
        .unwrap();
        core.workspace
            .create_chat("parent", None, Some(&core.device_id), None, None)
            .unwrap();
        core.workspace
            .create_child_chat("child", None, Some(&core.device_id), None, None, Some("parent"), None)
            .unwrap();
        core.workspace
            .create_chat("noisy", None, Some(&core.device_id), None, None)
            .unwrap();

        core.sessions
            .delegations()
            .register(NewTask {
                parent_chat_id: "parent".into(),
                parent_turn_id: "t1".into(),
                child_chat_id: "child".into(),
                target_device_id: core.device_id.clone(),
                message_id: "m1".into(),
                harness: HarnessId::Mock,
                model: None,
                title: "Child work".into(),
                mode: DelegationMode::Async,
                completion_wake: CompletionWake::Always,
                baseline: DelegationBaseline::default(),
            })
            .unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            while !core
                .sessions
                .session_status("parent")
                .is_some_and(|s| s.waiting.is_some())
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("parent enters waiting");

        let old = Utc::now()
            - chrono::Duration::milliseconds(zeron_proto::view::SESSION_HEARTBEAT_MS + 5_000);
        core.sessions.set_updated_at_for_tests("parent", old);

        let churn_workspace = core.workspace.clone();
        let churn_device = core.device_id.clone();
        let churn = tokio::spawn(async move {
            for i in 0..20 {
                let mut noisy = row(if i % 2 == 0 {
                    SessionStatus::Working
                } else {
                    SessionStatus::Idle
                });
                noisy.chat_id = "noisy".into();
                noisy.device_id = churn_device.clone();
                noisy.updated_at = Utc::now();
                churn_workspace.record_session(&noisy);
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        });

        tokio::time::timeout(Duration::from_secs(2), async {
            while core
                .sessions
                .session_status("parent")
                .is_none_or(|s| s.updated_at <= old)
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("parent heartbeat must not be starved by session churn");

        let parent = core.sessions.session_status("parent").unwrap();
        assert!(parent.waiting.is_some());
        assert!(
            zeron_proto::view::waiting(Some(&parent), Utc::now()).is_some(),
            "parent waiting row remains fresh"
        );
        churn.abort();
        core.shutdown().await;
    }
}
