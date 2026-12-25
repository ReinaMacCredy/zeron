//! The workspace registry replica and its derived [`WorkspaceSnapshot`].
//!
//! The replica is a [`RegistryDoc`] shared (`Arc<Mutex<_>>`) with the
//! `zeron_sync::RegistryClient` in live mode; Demo mode's replica is
//! local-only (writes fold straight into its rows). A read decodes the rows
//! written since the one before, and a rebuild redoes the list's rows that
//! read one of those, or whose time has come ([`view::Kept`]).

mod since;
mod tasks;
mod threads;
mod today;
mod view;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use chrono::{DateTime, SubsecRound, Utc};
use zeron_doc::{RegistryDoc, Touched, WorkspaceState};
use zeron_proto::{
    AgentAccountsSnapshot, ChangeRequestListItem, CheckoutChangeRequestStatus, LimitResume,
    LimitResumes, Session, SidebarPreferences, TodayRuns,
};

pub use since::{MovedLists, WorkspaceChange};
pub use threads::{ThreadGroup, ThreadLine, ThreadList, ThreadMark};
pub use tasks::{ContextChat, HostRef, OutlineRow, TaskDetail, TaskDraft, TaskRow, TasksPage};
pub(crate) use tasks::{
    detail as task_detail, outline as task_outline, outline_docs as task_outline_docs,
    trees as task_trees,
};
pub(crate) use today::Ask;
pub use today::{TodayPage, TodayPart, TodayPullRequests, TodaySlot, TodayTask, TodayUsage};
pub(crate) use view::{DeriveContext, Kept, Moved, TodayRefresh, device_online};
pub use view::{
    DeviceView, FrontGroup, FrontPage, PROJECT_COLOR_COUNT, ProjectRef, ProjectView, PullRequestGroups,
    SearchField, SearchHit, SectionView, SessionRow, SidebarView, WorkspaceSnapshot,
    project_color_index, relative_time_label,
};

use crate::{lock, read, write};

/// An app asks from two threads, and drops the answer that comes second.
const HANDED: usize = 4;

/// The registry as last read.
struct Replica {
    state: Arc<WorkspaceState>,
    /// The copy before `state` and what it lacks. An open chat holds the one it last drew, so writes go to
    /// the other in turn: copying the whole state for each costs more than the rest of a rebuild.
    spare: Option<(Arc<WorkspaceState>, Touched)>,
    prefs: Option<Arc<SidebarPreferences>>,
    /// Read since the last rebuild.
    touched: Touched,
}

impl Default for Replica {
    fn default() -> Self {
        Self {
            state: Arc::new(WorkspaceState {
                devices: vec![],
                spaces: vec![],
                chats: vec![],
                sessions: vec![],
                tasks: vec![],
            }),
            spare: None,
            prefs: None,
            touched: Touched::default(),
        }
    }
}

impl Replica {
    fn catch_up(&mut self, doc: &mut RegistryDoc) {
        let touched = doc.take_touched();
        if touched.is_empty() {
            return;
        }
        if touched.sidebar() {
            self.prefs = doc.sidebar_preferences().map(Arc::new);
        }
        self.touched.add(&touched);
        let read = if touched.is_everything() {
            self.spare = None;
            doc.read_all().map(|state| self.state = Arc::new(state))
        } else if let Some(state) = Arc::get_mut(&mut self.state) {
            if let Some((_, lacks)) = &mut self.spare {
                lacks.add(&touched);
            }
            doc.reread(state, &touched)
        } else {
            let (mut next, mut lacks) =
                self.spare.take().unwrap_or_else(|| (self.state.clone(), Touched::default()));
            lacks.add(&touched);
            let read = doc.reread(Arc::make_mut(&mut next), &lacks);
            self.spare = Some((std::mem::replace(&mut self.state, next), touched));
            read
        };
        if let Err(err) = read {
            tracing::warn!(error = %err, "registry read failed");
        }
    }
}

pub(crate) struct WorkspaceStore {
    doc: Arc<Mutex<RegistryDoc>>,
    presence: Mutex<HashMap<String, i64>>,
    change_requests: Mutex<Arc<view::ChangeRequests>>,
    limits: Mutex<HashMap<String, LimitResumes>>,
    limits_rev: AtomicU64,
    host_sessions: Mutex<Arc<view::HostSessions>>,
    settle_days: Mutex<HashMap<String, u32>>,
    sidebar: Mutex<SidebarView>,
    today_refresh: Mutex<TodayRefresh>,
    today_runs: Mutex<Arc<HashMap<String, TodayRuns>>>,
    accounts: Mutex<Arc<HashMap<String, AgentAccountsSnapshot>>>,
    today_prs: Mutex<Arc<HashMap<String, Vec<ChangeRequestListItem>>>>,
    /// What moved in the tables above since the last rebuild: noted after the write, taken before the read.
    moved: Mutex<Moved>,
    replica: Mutex<Replica>,
    snapshot: RwLock<Arc<WorkspaceSnapshot>>,
    /// The last few an app took through [`Self::since`]: its own copy is one of them.
    handed: Mutex<VecDeque<Arc<WorkspaceSnapshot>>>,
    kept: Mutex<Kept>,
    revision: AtomicU64,
}

impl WorkspaceStore {
    pub(crate) fn new(doc: RegistryDoc) -> Self {
        Self {
            doc: Arc::new(Mutex::new(doc)),
            presence: Mutex::new(HashMap::new()),
            change_requests: Mutex::default(),
            limits: Mutex::new(HashMap::new()),
            limits_rev: AtomicU64::new(0),
            host_sessions: Mutex::default(),
            settle_days: Mutex::new(HashMap::new()),
            sidebar: Mutex::new(SidebarView::default()),
            today_refresh: Mutex::new(TodayRefresh::default()),
            today_runs: Mutex::default(),
            accounts: Mutex::default(),
            today_prs: Mutex::default(),
            moved: Mutex::default(),
            replica: Mutex::default(),
            snapshot: RwLock::new(Arc::new(WorkspaceSnapshot::default())),
            handed: Mutex::default(),
            kept: Mutex::default(),
            revision: AtomicU64::new(0),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn doc(&self) -> &Arc<Mutex<RegistryDoc>> {
        &self.doc
    }

    pub(crate) fn mutate<R>(&self, f: impl FnOnce(&mut RegistryDoc) -> R) -> R {
        f(&mut lock(&self.doc))
    }

    fn replica(&self) -> MutexGuard<'_, Replica> {
        let mut doc = lock(&self.doc);
        let mut replica = lock(&self.replica);
        replica.catch_up(&mut doc);
        replica
    }

    pub(crate) fn state(&self) -> (Arc<WorkspaceState>, Option<Arc<SidebarPreferences>>) {
        let replica = self.replica();
        (replica.state.clone(), replica.prefs.clone())
    }

    pub(crate) fn bots(&self) -> Vec<(zeron_proto::Bot, Vec<String>)> {
        let bots = lock(&self.doc).read_bots().unwrap_or_default();
        let (state, _) = self.state();
        bots.into_iter()
            .map(|bot| {
                let mut chats: Vec<&zeron_proto::Chat> = state
                    .chats
                    .iter()
                    .filter(|chat| !chat.archived && bot.owns(chat))
                    .collect();
                chats.sort_by_key(|chat| {
                    std::cmp::Reverse(chat.last_message_at.unwrap_or(chat.created_at))
                });
                let ids = chats.into_iter().map(|chat| chat.id.clone()).collect();
                (bot, ids)
            })
            .collect()
    }

    pub(crate) fn chat(&self, chat_id: &str) -> Option<zeron_proto::Chat> {
        view::chat_of(&self.replica().state, chat_id).cloned()
    }

    pub(crate) fn set_presence(&self, device_id: &str, at_ms: i64) {
        lock(&self.presence).insert(device_id.to_owned(), at_ms);
    }

    #[allow(dead_code)]
    pub(crate) fn replace_presence(&self, presence: HashMap<String, i64>) {
        *lock(&self.presence) = presence;
    }

    pub(crate) fn presence(&self) -> HashMap<String, i64> {
        lock(&self.presence).clone()
    }

    pub(crate) fn put_change_request(&self, status: CheckoutChangeRequestStatus) {
        let checkout = status.checkout_id.clone();
        {
            let mut all = lock(&self.change_requests);
            let of = Arc::make_mut(&mut all).entry(checkout.clone()).or_default();
            of.retain(|s| {
                !(s.device_id == status.device_id
                    && s.cwd == status.cwd
                    && s.branch == status.branch)
            });
            of.push(status);
        }
        lock(&self.moved).checkouts.insert(checkout);
    }

    pub(crate) fn put_limits(&self, device_id: &str, limits: LimitResumes) -> bool {
        let mut all = lock(&self.limits);
        if all.get(device_id) == Some(&limits) {
            return false;
        }
        all.insert(device_id.to_owned(), limits);
        self.limits_rev.fetch_add(1, Ordering::AcqRel);
        true
    }

    pub(crate) fn limit(&self, chat_id: &str) -> Option<LimitResume> {
        lock(&self.limits)
            .values()
            .flat_map(|l| &l.chats)
            .find(|c| c.chat_id == chat_id)
            .cloned()
    }

    pub(crate) fn limits(&self) -> HashMap<String, LimitResumes> {
        lock(&self.limits).clone()
    }

    pub(crate) fn limits_rev(&self) -> u64 {
        self.limits_rev.load(Ordering::Acquire)
    }

    pub(crate) fn put_settle_days(&self, device_id: &str, days: u32) {
        if lock(&self.settle_days).insert(device_id.to_owned(), days) != Some(days) {
            lock(&self.moved).settle_days = true;
        }
    }

    pub(crate) fn put_today(
        &self,
        device_id: &str,
        runs: Option<TodayRuns>,
        accounts: Option<AgentAccountsSnapshot>,
    ) {
        if let Some(runs) = runs {
            Arc::make_mut(&mut lock(&self.today_runs)).insert(device_id.to_owned(), runs);
        }
        if let Some(accounts) = accounts {
            Arc::make_mut(&mut lock(&self.accounts)).insert(device_id.to_owned(), accounts);
        }
    }

    pub(crate) fn put_today_pull_requests(
        &self,
        device_id: &str,
        items: Vec<ChangeRequestListItem>,
    ) -> bool {
        let mut hosts = lock(&self.today_prs);
        let changed = hosts
            .get(device_id)
            .map_or(!items.is_empty(), |before| *before != items);
        if changed {
            Arc::make_mut(&mut hosts).insert(device_id.to_owned(), items);
        }
        changed
    }

    pub(crate) fn set_sidebar_view(&self, view: SidebarView) {
        *lock(&self.sidebar) = view;
    }

    /// Runs to a question that is not the `last` leave the card telling of the later one that failed.
    pub(crate) fn today_loaded(&self, last: bool) {
        let mut refresh = lock(&self.today_refresh);
        refresh.updated = Some(chrono::Local::now());
        refresh.failed &= !last;
    }

    pub(crate) fn today_failed(&self) {
        lock(&self.today_refresh).failed = true;
    }

    /// A host's stream also carries other devices' registry copies, whose
    /// background work is always empty: only its own chats are kept.
    pub(crate) fn put_host_sessions(&self, device_id: &str, sessions: Vec<Session>) -> bool {
        let own: HashMap<String, Session> = sessions
            .into_iter()
            .filter(|s| s.device_id == device_id)
            .map(|s| (s.chat_id.clone(), s))
            .collect();
        let said = {
            let mut all = lock(&self.host_sessions);
            if all.get(device_id) == Some(&own) {
                return false;
            }
            let before = Arc::make_mut(&mut all)
                .insert(device_id.to_owned(), own.clone())
                .unwrap_or_default();
            let gone = before.keys().filter(|id| !own.contains_key(*id));
            let other = own.iter().filter(|(id, s)| before.get(*id) != Some(s));
            gone.chain(other.map(|(id, _)| id)).cloned().collect::<Vec<_>>()
        };
        lock(&self.moved).chats.extend(said);
        true
    }

    /// The host's row for this chat, once that host's list is here; the row is `None` when it has none.
    pub(crate) fn host_session(&self, chat_id: &str) -> Option<Option<Session>> {
        let device_id = self.chat(chat_id)?.device_id;
        let all = lock(&self.host_sessions);
        let own = all.get(&device_id)?;
        Some(own.get(chat_id).cloned())
    }

    pub(crate) fn drop_host_sessions(&self, device_id: &str) -> bool {
        let Some(own) = Arc::make_mut(&mut lock(&self.host_sessions)).remove(device_id) else {
            return false;
        };
        lock(&self.moved).chats.extend(own.into_keys());
        true
    }

    pub(crate) fn threads_of(&self, lead: &str) -> ThreadList {
        let (state, _) = self.state();
        let steps = lock(&self.doc).read_task_steps().unwrap_or_default();
        threads::list(lead, &state, &steps, &self.snapshot(), chrono::Utc::now())
    }

    pub(crate) fn snapshot(&self) -> Arc<WorkspaceSnapshot> {
        read(&self.snapshot).clone()
    }

    /// What moved since `revision`, or everything where that is not one handed over lately.
    pub(crate) fn since(&self, revision: u64) -> WorkspaceChange {
        let (old, now) = {
            let mut handed = lock(&self.handed);
            let now = self.snapshot();
            let old = handed.iter().find(|taken| taken.revision == revision).cloned();
            if handed.back().is_none_or(|last| last.revision != now.revision) {
                handed.push_back(now.clone());
                if handed.len() > HANDED {
                    handed.pop_front();
                }
            }
            (old.unwrap_or_default(), now)
        };
        WorkspaceChange::between(&old, now)
    }

    pub(crate) fn recompute(
        &self,
        self_device_id: &str,
        send_states: &HashMap<String, crate::SendState>,
        asks: &HashMap<String, Ask>,
        synced: bool,
    ) -> Option<u64> {
        self.recompute_at(Utc::now, self_device_id, send_states, asks, synced)
    }

    /// The time is read once the turn has come: one read before would be a clock set back, and redo every row.
    fn recompute_at(
        &self,
        clock: impl FnOnce() -> DateTime<Utc>,
        self_device_id: &str,
        send_states: &HashMap<String, crate::SendState>,
        asks: &HashMap<String, Ask>,
        synced: bool,
    ) -> Option<u64> {
        let mut kept = lock(&self.kept);
        let mut moved = std::mem::take(&mut *lock(&self.moved));
        let (state, prefs) = {
            let mut replica = self.replica();
            moved.registry = std::mem::take(&mut replica.touched);
            (replica.state.clone(), replica.prefs.clone())
        };
        let presence = self.presence();
        let change_requests = lock(&self.change_requests).clone();
        let host_sessions = lock(&self.host_sessions).clone();
        let settle_days = lock(&self.settle_days).clone();
        let today_runs = lock(&self.today_runs).clone();
        let accounts = lock(&self.accounts).clone();
        let today_prs = lock(&self.today_prs).clone();
        let sidebar = *lock(&self.sidebar);
        let today_refresh = *lock(&self.today_refresh);
        let previous = self.snapshot();
        let mut next = kept.rebuild(
            &state,
            prefs.as_deref(),
            &DeriveContext {
                self_device_id,
                now: clock().trunc_subsecs(3),
                presence: &presence,
                change_requests: &change_requests,
                host_sessions: &host_sessions,
                send_states,
                asks,
                synced,
                settle_days: &settle_days,
                sidebar,
                today_refresh,
                today_runs: &today_runs,
                accounts: &accounts,
                today_prs: &today_prs,
                previous: (previous.revision > 0).then_some(&*previous),
            },
            &moved,
        )?;
        let revision = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        next.revision = revision;
        *write(&self.snapshot) = Arc::new(next);
        Some(revision)
    }
}
