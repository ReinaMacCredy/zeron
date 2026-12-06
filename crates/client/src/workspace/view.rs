//! Workspace view models — plain data, rebuilt from the registry replica and
//! cheap to diff (every row carries a content-hash `revision`, and unchanged
//! rows keep their `Arc` across snapshots).
//!
//! Ordering mirrors the desktop sidebar (`Shell::sidebar_visible_order`,
//! "In one list" + "Last updated"): pinned sessions in their shared manual
//! order, then the user's sections (each in its placed order), then everything
//! else in Inbox order, with settled chats on their own shelf. Archived and
//! delegated chats never appear in the active lists, step threads and
//! agent-opened chats nest under their lead, and a chat pointing at a deleted
//! project is hidden (projectless chats are first-class).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use chrono::{DateTime, Local, Utc};
use zeron_doc::WorkspaceState;
use zeron_proto::sidebar_view::{
    SidebarOrganization, SidebarSort, compare_sidebar_rows, promote_group,
};
use zeron_proto::view::{attention_rank, display_status, project_key, representative_space};
use zeron_proto::{
    ChangeRequestState, ChangeRequestSummary, Chat, ChatIndicator, CheckoutChangeRequestStatus,
    Device, SETTLE_AFTER_DAYS_DEFAULT, Session, SidebarPreferences, SleepState, Space, WaitingKind,
};

use crate::catalog;
use crate::connectivity::{PRESENCE_FRESH_MS, SendState};

/// Size of the project color palette [`ProjectRef::color_index`] indexes —
/// the desktop's monogram palette (`ui/src/shell/project_icon.rs`).
pub const PROJECT_COLOR_COUNT: u32 = 8;

/// Stable palette slot for a project, exactly as the desktop picks its
/// monogram tone: 32-bit FNV-1a of the project's path (`"home"` without a
/// project), so a project has the same color on every device.
pub fn project_color_index(space_path: &str) -> u32 {
    let hash = space_path.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    hash % PROJECT_COLOR_COUNT
}

/// Compact age label for list rows: `now`, `34m`, `4h`, `2d` (legacy
/// `relativeTime`). Future timestamps read as `now`.
pub fn relative_time_label(at_ms: i64, now_ms: i64) -> String {
    let secs = (now_ms - at_ms).max(0) / 1000;
    match secs {
        0..60 => "now".to_owned(),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectRef {
    pub id: String,
    pub name: String,
    pub color_index: u32,
}

/// One session row, as every list renders it.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub id: String,
    /// Content hash of every field below — equal ⇒ nothing to redraw.
    pub revision: u64,
    /// Display title ("New session" when untitled).
    pub title: String,
    pub has_title: bool,
    pub preview: Option<String>,
    /// `None` = projectless session (runs in the host's home folder).
    pub project: Option<ProjectRef>,
    pub device_id: String,
    pub device_name: Option<String>,
    pub device_online: bool,
    /// Runs on its own Cloud machine (which a send wakes).
    pub is_cloud: bool,
    pub harness: Option<String>,
    pub harness_label: Option<String>,
    pub harness_marks: Vec<String>,
    pub instance_id: Option<String>,
    pub model: Option<String>,
    pub model_label: Option<String>,
    pub reasoning: Option<String>,
    pub branch: Option<String>,
    pub cwd: Option<String>,
    pub indicator: ChatIndicator,
    /// Native host status (45s staleness-gated). Stop/busy logic keys off
    /// this; terminal reports and outgoing sends are not native run evidence.
    pub host_indicator: ChatIndicator,
    /// Working only because background subagents run: no turn is in flight.
    pub held_by_subagents: bool,
    /// Run start of the live turn while Working/AwaitingInput.
    pub working_since_ms: Option<i64>,
    /// The desktop sidebar's ring: the host's own background work, with its
    /// task count (0 while a turn is held on subagents).
    pub background_ring: Option<u32>,
    /// "2 subagents · 1 shell", in place of the status while Working.
    pub background_label: Option<String>,
    pub compacting: bool,
    /// `last_message_at`, falling back to `created_at` (the sort key).
    pub last_activity_ms: i64,
    /// [`relative_time_label`] of `last_activity_ms` at derive time (the 1 Hz
    /// re-derive refreshes it; it changes at most once a minute).
    pub time_label: String,
    pub created_at_ms: i64,
    pub unseen: bool,
    pub archived: bool,
    pub pinned: bool,
    pub section_id: Option<String>,
    pub pull_request: Option<ChangeRequestSummary>,
    /// Oldest unadopted send from this device, if any.
    pub send_state: Option<SendState>,
    pub parent_chat_id: Option<String>,
    /// On the Settled shelf by its host's `settle_after_days` or a Settle.
    pub settled: bool,
    pub sidechat_of: Option<String>,
    /// Fixed 24 h from creation; an expired sidechat takes no more sends.
    pub sidechat_expired: bool,
    pub sidechats: Vec<String>,
    /// A child its parent's agent delegated to ([`zeron_proto::ChildKind::Subagent`]).
    pub delegated: bool,
    /// What it waits on while [`ChatIndicator::Waiting`], first things first,
    /// each in a line ("Codex · Mac mini · Fix the parser"): empty when it
    /// only blocks on another chat mid-turn.
    pub waiting_on: Vec<String>,
    /// Since when (ms).
    pub waiting_since_ms: Option<i64>,
    /// A subagent it delegated to asks the person for approval or an answer.
    pub child_asks: bool,
    /// Sync room generation (2 = chat2; 1 = legacy, not dialable).
    pub room_gen: u32,
    /// Asleep until then (ms; the Activity view's Asleep), as
    /// [`Chat::sleep_state`] reads it at derive time. `None` when awake or
    /// woken.
    pub sleep_until_ms: Option<i64>,
    /// Woke from sleep then (ms: its time came, or it asked for the person)
    /// and not seen since. `None` otherwise.
    pub woke_at_ms: Option<i64>,
    /// Waiting ([`ChatIndicator::Waiting`]) on a background process its
    /// agent said it waits on: one the person may stop waiting on
    /// (`StopWaiting`). A background agent's wait isn't theirs to end.
    pub waits_on_process: bool,
    pub move_banner: Option<zeron_proto::handoff::MoveBanner>,
    pub move_chat_id: Option<String>,
    pub move_composer_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectionView {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub sessions: Vec<Arc<SessionRow>>,
}

/// How the front page is organized and sorted, as the desktop sidebar's
/// Organize and Sort menus. The phone defaults to Inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarView {
    pub organization: SidebarOrganization,
    pub sort: SidebarSort,
    pub active_first: bool,
}

impl Default for SidebarView {
    fn default() -> Self {
        Self {
            organization: SidebarOrganization::Inbox,
            sort: SidebarSort::LastUpdated,
            active_first: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TodayRefresh {
    pub updated: Option<DateTime<Local>>,
    pub failed: bool,
}

/// One "By project" or "By device" group of [`FrontPage::recent`].
#[derive(Debug, Clone, PartialEq)]
pub struct FrontGroup {
    pub id: String,
    pub name: String,
    pub sessions: Vec<Arc<SessionRow>>,
}

/// The "Threads" page — the desktop sidebar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontPage {
    pub pinned: Vec<Arc<SessionRow>>,
    pub sections: Vec<SectionView>,
    /// Unsettled rows in the view's order: Inbox order under Inbox, else the
    /// chosen sort (Active first when asked).
    pub recent: Vec<Arc<SessionRow>>,
    /// `recent` by project (the projectless Chats group first) or by device;
    /// empty when the view draws one list.
    pub groups: Vec<FrontGroup>,
    /// Newest settle first; only Inbox has the shelf.
    pub settled: Vec<Arc<SessionRow>>,
    /// Rows drawn under their lead or creator instead of in the lists above.
    pub nested: HashMap<String, Vec<Arc<SessionRow>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub color_index: u32,
    pub device_id: String,
    pub device_name: Option<String>,
    pub device_online: bool,
    /// Lives on Cloud alone: a GitHub repository each session clones.
    pub is_cloud: bool,
    /// The GitHub repository (`owner/name`) behind it, when known: Cloud
    /// can run its sessions when it reaches it.
    pub github_repo: Option<String>,
    pub git_detected: bool,
    pub created_at_ms: i64,
    /// The repository project this checkout belongs to
    /// ([`zeron_proto::view::project_key`]): clones and worktrees of one
    /// repository, on any device, share it.
    pub group_key: String,
    /// The group's name — its representative checkout's — shared by every
    /// member, like `color_index`.
    pub group_name: String,
    /// Most urgent indicator among its active sessions (Idle when none).
    pub indicator: ChatIndicator,
    pub unseen_count: u32,
    /// Active sessions, recency order (the desktop's by-project grouping).
    pub sessions: Vec<Arc<SessionRow>>,
}

/// Sessions with a change request, by provider state. (The proto carries no
/// draft flag yet — drafts read as Open.)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PullRequestGroups {
    pub open: Vec<Arc<SessionRow>>,
    pub merged: Vec<Arc<SessionRow>>,
    pub closed: Vec<Arc<SessionRow>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub online: bool,
    pub last_seen_ms: Option<i64>,
    pub version: Option<String>,
    pub capabilities: Vec<String>,
    /// Can run sessions (desktop/server engines — not phones).
    pub is_execution_host: bool,
    /// This device.
    pub is_self: bool,
    pub session_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    Title,
    Project,
    Branch,
    Preview,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub session: Arc<SessionRow>,
    pub score: u32,
    /// The strongest field that matched.
    pub field: SearchField,
}

/// Everything the workspace screens render. Immutable; replaced wholesale.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkspaceSnapshot {
    /// Bumped only when content changed.
    pub revision: u64,
    pub computed_at_ms: i64,
    /// Sidebar preferences are known (cached or synced) — pin/section edits
    /// are allowed. False on a fresh install before the first registry sync.
    pub pins_ready: bool,
    /// The registry has reached this device at least once (or demo).
    pub synced: bool,
    pub front: FrontPage,
    pub projects: Vec<ProjectView>,
    /// Active sessions without a project.
    pub projectless: Vec<Arc<SessionRow>>,
    pub pull_requests: PullRequestGroups,
    pub archived: Vec<Arc<SessionRow>>,
    pub devices: Vec<DeviceView>,
    /// Cloud's per-session machines: never listed, but a chat hosted on one
    /// still needs its version and capabilities.
    cloud_machines: Vec<DeviceView>,
    pub tasks: super::TasksPage,
    pub today: super::TodayPage,
    /// Every chat row (archived and children included), by id.
    pub sessions: HashMap<String, Arc<SessionRow>>,
    children: HashMap<String, Vec<Arc<SessionRow>>>,
    content_hash: u64,
}

impl WorkspaceSnapshot {
    pub fn session(&self, chat_id: &str) -> Option<&Arc<SessionRow>> {
        self.sessions.get(chat_id)
    }

    pub fn project(&self, space_id: &str) -> Option<&ProjectView> {
        self.projects.iter().find(|p| p.id == space_id)
    }

    /// Any device by id, a Cloud session machine included.
    pub fn device(&self, device_id: &str) -> Option<&DeviceView> {
        self.devices
            .iter()
            .chain(&self.cloud_machines)
            .find(|d| d.id == device_id)
    }

    /// Execution hosts (new-session / new-project pickers).
    pub fn execution_devices(&self) -> Vec<DeviceView> {
        self.devices
            .iter()
            .filter(|d| d.is_execution_host)
            .cloned()
            .collect()
    }

    /// Side chats / subagent chats hanging off `parent_id`, recency order.
    pub fn children(&self, parent_id: &str) -> &[Arc<SessionRow>] {
        self.children.get(parent_id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn content_hash(&self) -> u64 {
        self.content_hash
    }

    /// Case-insensitive search over titles, project names, branches and
    /// previews. Every whitespace-separated term must match some field.
    /// Active sessions rank above archived ones; ties break by recency.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let terms: Vec<String> = query.split_whitespace().map(|t| t.to_lowercase()).collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<SearchHit> = self
            .sessions
            .values()
            .filter_map(|row| score_row(row, &terms).map(|(score, field)| (row, score, field)))
            .map(|(row, score, field)| SearchHit {
                session: row.clone(),
                score: if row.archived { score / 2 } else { score },
                field,
            })
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then(b.session.last_activity_ms.cmp(&a.session.last_activity_ms))
                .then(a.session.id.cmp(&b.session.id))
        });
        hits.truncate(limit);
        hits
    }
}

fn score_row(row: &SessionRow, terms: &[String]) -> Option<(u32, SearchField)> {
    let title = row.title.to_lowercase();
    let project = row
        .project
        .as_ref()
        .map(|p| p.name.to_lowercase())
        .unwrap_or_default();
    let branch = row.branch.as_deref().unwrap_or("").to_lowercase();
    let preview = row.preview.as_deref().unwrap_or("").to_lowercase();
    let mut total = 0u32;
    let mut best: Option<(u32, SearchField)> = None;
    for term in terms {
        let candidates = [
            (&title, SearchField::Title, 100u32),
            (&project, SearchField::Project, 40),
            (&branch, SearchField::Branch, 30),
            (&preview, SearchField::Preview, 20),
        ];
        let mut term_best: Option<(u32, SearchField)> = None;
        for (haystack, field, weight) in candidates {
            if let Some(at) = haystack.find(term.as_str()) {
                let prefix_bonus =
                    if at == 0 || !haystack.as_bytes()[at - 1].is_ascii_alphanumeric() {
                        weight / 2
                    } else {
                        0
                    };
                let score = weight + prefix_bonus;
                if term_best.is_none_or(|(s, _)| score > s) {
                    term_best = Some((score, field));
                }
            }
        }
        let (score, field) = term_best?;
        total += score;
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, field));
        }
    }
    best.map(|(_, field)| (total, field))
}

/// Inputs that are not in the registry replica.
pub(crate) struct DeriveContext<'a> {
    pub self_device_id: &'a str,
    pub now: DateTime<Utc>,
    /// Newest presence heartbeat per device (epoch ms).
    pub presence: &'a HashMap<String, i64>,
    pub change_requests: &'a [CheckoutChangeRequestStatus],
    /// Each host's own sessions, carrying the background work the registry lacks.
    pub host_sessions: &'a std::collections::BTreeMap<String, Vec<Session>>,
    pub asks: &'a HashMap<String, super::Ask>,
    /// Oldest-unadopted-send state per chat (open sessions only).
    pub send_states: &'a HashMap<String, SendState>,
    pub synced: bool,
    /// Each host's `settle_after_days`, where fetched.
    pub settle_days: &'a HashMap<String, u32>,
    pub sidebar: SidebarView,
    pub today_refresh: TodayRefresh,
    pub today_runs: &'a HashMap<String, zeron_proto::TodayRuns>,
    pub accounts: &'a HashMap<String, zeron_proto::AgentAccountsSnapshot>,
    pub today_prs: &'a HashMap<String, Vec<zeron_proto::ChangeRequestListItem>>,
    pub previous: Option<&'a WorkspaceSnapshot>,
}

impl DeriveContext<'_> {
    fn settled_at(&self, chat: &Chat, status: ChatIndicator) -> Option<DateTime<Utc>> {
        let days = self
            .settle_days
            .get(&chat.device_id)
            .copied()
            .unwrap_or(SETTLE_AFTER_DAYS_DEFAULT);
        chat.inbox_settled_at(status, days, self.now)
    }
}

/// A device's display name, or `None` when it has none worth showing (blank,
/// or the engine's legacy `unknown-device` sentinel). Never an id.
pub(crate) fn device_display_name(device: &Device) -> Option<String> {
    let name = device.name.trim();
    (!name.is_empty() && name != "unknown-device").then(|| name.to_owned())
}

const CLOUD_NAME: &str = "Cloud";

/// A Cloud device: the logical one Cloud projects belong to, or a session's
/// own machine.
pub(crate) fn is_cloud_device(device_id: &str) -> bool {
    device_id.starts_with(zeron_proto::CLOUD_DEVICE_PREFIX)
}

fn is_execution_host(device: &Device) -> bool {
    !matches!(device.platform.as_str(), "ios" | "android" | "ipados")
}

pub(crate) fn device_online(
    device_id: &str,
    presence: &HashMap<String, i64>,
    self_device_id: &str,
    now_ms: i64,
) -> bool {
    device_id == self_device_id
        || presence
            .get(device_id)
            .is_some_and(|at| now_ms - at < PRESENCE_FRESH_MS)
}

fn sort_key(chat: &Chat) -> DateTime<Utc> {
    chat.last_message_at.unwrap_or(chat.created_at)
}

fn sort_recency(rows: &mut [&Chat]) {
    rows.sort_by(|a, b| sort_key(b).cmp(&sort_key(a)).then_with(|| a.id.cmp(&b.id)));
}

/// The desktop Inbox key without its live-turn marks: activity, with an
/// Unsettle anchoring the chat as fresh.
fn inbox_key(chat: &Chat) -> DateTime<Utc> {
    chat.unsettled_at
        .map_or(sort_key(chat), |at| at.max(sort_key(chat)))
}

/// One level, as the desktop sidebar: an agent-opened chat under its
/// creator, both listed; a parent that is itself nested keeps its own
/// children as rows.
fn nest_parents<'a>(
    listed: &HashSet<&'a str>,
    state: &'a WorkspaceState,
) -> HashMap<&'a str, &'a str> {
    let mut parent: HashMap<&str, &str> = HashMap::new();
    for chat in &state.chats {
        if let Some(creator) = chat.created_by_chat_id.as_deref()
            && creator != chat.id
            && listed.contains(chat.id.as_str())
            && listed.contains(creator)
        {
            parent.entry(chat.id.as_str()).or_insert(creator);
        }
    }
    let children: HashSet<&str> = parent.keys().copied().collect();
    parent.retain(|_, lead| !children.contains(lead));
    parent
}

/// desktop `change_request_for_chat`: the latest resolution for the chat's
/// own (device, repo root, branch, checkout).
pub(crate) fn change_request_for_chat<'a>(
    chat: &Chat,
    statuses: &'a [CheckoutChangeRequestStatus],
) -> Option<&'a ChangeRequestSummary> {
    let source = chat.source_context.as_ref()?;
    let branch = source.branch.trim();
    if branch.is_empty() {
        return None;
    }
    statuses
        .iter()
        .find(|status| {
            status.device_id == chat.device_id
                && status.cwd == source.repo_root
                && status.branch == branch
                && !status.checkout_id.is_empty()
                && status.checkout_id == source.checkout_id
        })
        .and_then(|status| status.change_request.as_ref())
}

fn hash_row(row: &SessionRow) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    row.id.hash(&mut h);
    row.title.hash(&mut h);
    row.has_title.hash(&mut h);
    row.preview.hash(&mut h);
    row.project.hash(&mut h);
    row.device_id.hash(&mut h);
    row.device_name.hash(&mut h);
    row.device_online.hash(&mut h);
    row.is_cloud.hash(&mut h);
    row.harness.hash(&mut h);
    row.harness_marks.hash(&mut h);
    row.instance_id.hash(&mut h);
    row.model.hash(&mut h);
    row.reasoning.hash(&mut h);
    row.branch.hash(&mut h);
    row.cwd.hash(&mut h);
    attention_rank(row.indicator).hash(&mut h);
    attention_rank(row.host_indicator).hash(&mut h);
    row.held_by_subagents.hash(&mut h);
    row.working_since_ms.hash(&mut h);
    row.background_ring.hash(&mut h);
    row.background_label.hash(&mut h);
    row.compacting.hash(&mut h);
    row.last_activity_ms.hash(&mut h);
    row.time_label.hash(&mut h);
    row.created_at_ms.hash(&mut h);
    row.unseen.hash(&mut h);
    row.archived.hash(&mut h);
    row.pinned.hash(&mut h);
    row.section_id.hash(&mut h);
    if let Some(pr) = &row.pull_request {
        pr.number.hash(&mut h);
        pr.url.hash(&mut h);
        pr.title.hash(&mut h);
        (pr.state as u8).hash(&mut h);
    }
    row.send_state.hash(&mut h);
    row.parent_chat_id.hash(&mut h);
    row.settled.hash(&mut h);
    row.sidechat_of.hash(&mut h);
    row.sidechat_expired.hash(&mut h);
    row.sidechats.hash(&mut h);
    row.room_gen.hash(&mut h);
    row.sleep_until_ms.hash(&mut h);
    row.woke_at_ms.hash(&mut h);
    row.waits_on_process.hash(&mut h);
    row.delegated.hash(&mut h);
    row.waiting_on.hash(&mut h);
    row.waiting_since_ms.hash(&mut h);
    row.child_asks.hash(&mut h);
    if let Some(banner) = &row.move_banner {
        banner.title.hash(&mut h);
        banner.detail.hash(&mut h);
        banner.open.hash(&mut h);
        banner.cancel.hash(&mut h);
        banner.failed.hash(&mut h);
    }
    row.move_chat_id.hash(&mut h);
    row.move_composer_note.hash(&mut h);
    h.finish()
}

struct RowContext<'a> {
    all_spaces: &'a [Space],
    spaces: HashMap<&'a str, &'a Space>,
    devices: HashMap<&'a str, &'a Device>,
    sessions: HashMap<&'a str, &'a Session>,
    host_sessions: HashMap<&'a str, &'a Session>,
    pinned: HashSet<&'a str>,
    section_of: HashMap<&'a str, &'a str>,
    sidechats: HashMap<&'a str, Vec<&'a Chat>>,
    /// Chats a delegated child of which asks the person something.
    asking_under: HashSet<&'a str>,
    chat_ids: HashSet<&'a str>,
}

/// One thing a chat waits on: a child chat's agent, its device where that's
/// another one, and its task; anything else by its label.
fn waiting_line(on: &zeron_proto::WaitingOn, chat: &Chat, rc: &RowContext<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if on.kind == WaitingKind::SubagentChat {
        parts.extend(on.harness.map(|h| catalog::harness_label(h.as_str())));
        parts.extend(
            on.device_id
                .as_deref()
                .filter(|device| *device != chat.device_id)
                .and_then(|device| rc.devices.get(device))
                .and_then(|device| device_display_name(device)),
        );
    }
    parts.push(zeron_proto::view::single_line(&on.label));
    parts.join(" · ")
}

fn build_row(chat: &Chat, rc: &RowContext<'_>, cx: &DeriveContext<'_>) -> Arc<SessionRow> {
    let now_ms = cx.now.timestamp_millis();
    let session = rc.sessions.get(chat.id.as_str()).copied();
    let send_state = cx.send_states.get(&chat.id).copied();
    let host_indicator = zeron_proto::view::native_display_status(chat, session, cx.now);
    // A delegated child isn't listed: what it asks the person shows on its
    // parent, unless that is at work (it answers what it can).
    let child_asks = rc.asking_under.contains(chat.id.as_str());
    let own = display_status(chat, session, cx.now);
    let indicator = match own {
        ChatIndicator::Waiting | ChatIndicator::Completed | ChatIndicator::Idle if child_asks => {
            ChatIndicator::AwaitingInput
        }
        own => own,
    };
    let ring = rc
        .host_sessions
        .get(chat.id.as_str())
        .filter(|_| send_state.is_none() && !chat.sidechat_expired(cx.now))
        .and_then(|s| zeron_proto::background::sidebar_ring(indicator, Some(s)).map(|n| (s, n)));
    let background_label = ring
        .filter(|_| indicator == ChatIndicator::Working)
        .and_then(|(s, _)| zeron_proto::background::ring_label(&s.background_tasks));
    let (sleep_until_ms, woke_at_ms) = match chat.sleep_state(cx.now) {
        SleepState::Awake => (None, None),
        SleepState::Asleep { until } => (Some(until.timestamp_millis()), None),
        SleepState::Woke { at } => (None, Some(at.timestamp_millis())),
    };
    let waits_on_process = indicator == ChatIndicator::Waiting
        && zeron_proto::view::waiting(session, cx.now)
            .is_some_and(|w| w.on.iter().any(|on| on.kind == WaitingKind::Process));
    // (Still waiting while a child's ask shows over it.)
    let waiting = session.filter(|_| own == ChatIndicator::Waiting);
    let waiting_on = waiting
        .and_then(|s| zeron_proto::view::waiting(Some(s), cx.now))
        .map(|w| w.on.iter().map(|on| waiting_line(on, chat, rc)).collect())
        .unwrap_or_default();
    let waiting_since_ms = waiting
        .and_then(|s| s.waiting.as_ref().map(|w| w.since).or(s.started_at))
        .map(|since| since.timestamp_millis());
    let working_since_ms = match host_indicator {
        ChatIndicator::Working | ChatIndicator::AwaitingInput => session
            .and_then(|s| s.started_at)
            .map(|t| t.timestamp_millis()),
        _ => None,
    };
    let project = chat
        .space_id
        .as_deref()
        .and_then(|id| rc.spaces.get(id))
        .map(|space| ProjectRef {
            id: space.id.clone(),
            name: space.display_name().to_owned(),
            // Clones of one repository share their representative's color.
            color_index: project_color_index(&representative_space(rc.all_spaces, space).path),
        });
    let device = rc.devices.get(chat.device_id.as_str());
    let config = chat.config.as_ref();
    let harness = config.and_then(|c| {
        serde_json::to_value(c.harness)
            .ok()?
            .as_str()
            .map(str::to_owned)
    });
    let model = config.and_then(|c| c.model.clone());
    let reasoning = config
        .and_then(|c| c.reasoning)
        .and_then(|r| serde_json::to_value(r).ok()?.as_str().map(str::to_owned));
    let title = chat
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let mut row = SessionRow {
        id: chat.id.clone(),
        revision: 0,
        title: title.unwrap_or("New session").to_owned(),
        has_title: title.is_some(),
        preview: chat
            .last_message_preview
            .as_deref()
            .map(zeron_proto::view::single_line)
            .filter(|p| !p.is_empty()),
        project,
        device_id: chat.device_id.clone(),
        device_name: if is_cloud_device(&chat.device_id) {
            Some(CLOUD_NAME.to_owned())
        } else {
            device.and_then(|d| device_display_name(d))
        },
        device_online: is_cloud_device(&chat.device_id)
            || device_online(&chat.device_id, cx.presence, cx.self_device_id, now_ms),
        is_cloud: is_cloud_device(&chat.device_id),
        harness_label: harness.as_deref().map(catalog::harness_label),
        harness_marks: chat
            .harness_marks()
            .into_iter()
            .filter_map(|h| serde_json::to_value(h).ok()?.as_str().map(str::to_owned))
            .collect(),
        instance_id: chat.config.as_ref().and_then(|c| c.instance_id.clone()),
        model_label: match (harness.as_deref(), model.as_deref()) {
            (Some(h), Some(m)) => Some(catalog::model_label(h, m)),
            (None, Some(m)) => Some(m.to_owned()),
            _ => None,
        },
        harness,
        model,
        reasoning,
        branch: chat
            .source_context
            .as_ref()
            .map(|s| s.branch.clone())
            .or_else(|| chat.branch.clone())
            .filter(|b| !b.trim().is_empty()),
        cwd: chat.cwd.clone(),
        indicator,
        host_indicator,
        held_by_subagents: host_indicator == ChatIndicator::Working
            && session.is_some_and(|s| s.held_by_subagents),
        working_since_ms,
        background_ring: ring.map(|(_, n)| n as u32),
        background_label,
        compacting: session.is_some_and(|s| s.compacting),
        last_activity_ms: sort_key(chat).timestamp_millis(),
        time_label: relative_time_label(sort_key(chat).timestamp_millis(), now_ms),
        created_at_ms: chat.created_at.timestamp_millis(),
        unseen: zeron_proto::view::has_unseen_activity(chat, session),
        archived: chat.archived,
        pinned: rc.pinned.contains(chat.id.as_str()),
        section_id: rc.section_of.get(chat.id.as_str()).map(|s| (*s).to_owned()),
        pull_request: change_request_for_chat(chat, cx.change_requests).cloned(),
        send_state,
        parent_chat_id: chat.created_by_chat_id.clone(),
        settled: cx.settled_at(chat, indicator).is_some(),
        sidechat_of: chat.sidechat_source_chat_id.clone(),
        sidechat_expired: chat.sidechat_expired(cx.now),
        sidechats: rc
            .sidechats
            .get(chat.id.as_str())
            .map(|list| list.iter().map(|c| c.id.clone()).collect())
            .unwrap_or_default(),
        delegated: chat.child_kind == Some(zeron_proto::ChildKind::Subagent),
        waiting_on,
        waiting_since_ms,
        child_asks,
        room_gen: chat.room_gen.unwrap_or(1),
        sleep_until_ms,
        woke_at_ms,
        waits_on_process,
        move_banner: zeron_proto::handoff::move_banner(chat),
        move_chat_id: chat
            .moved
            .as_ref()
            .map(|moved| moved.chat_id.clone())
            .filter(|id| rc.chat_ids.contains(id.as_str())),
        move_composer_note: zeron_proto::handoff::move_composer_note(chat),
    };
    row.revision = hash_row(&row);
    // Unchanged rows keep their Arc across snapshots (pointer-equal diffing).
    if let Some(previous) = cx.previous.and_then(|p| p.sessions.get(&chat.id))
        && previous.revision == row.revision
        && **previous == row
    {
        return previous.clone();
    }
    Arc::new(row)
}

/// The host mints a sidechat when the btw sheet opens; it lists only once used.
fn unstarted_sidechat(chat: &Chat, cx: &DeriveContext<'_>) -> bool {
    chat.sidechat_source_chat_id.is_some()
        && chat.last_message_at.is_none()
        && !cx.send_states.contains_key(&chat.id)
}

/// Build the whole snapshot. Pure given its inputs.
pub(crate) fn derive(
    state: &WorkspaceState,
    prefs: Option<&SidebarPreferences>,
    cx: &DeriveContext<'_>,
) -> WorkspaceSnapshot {
    let now_ms = cx.now.timestamp_millis();
    let pinned_order: &[String] = prefs.map_or(&[], |p| p.pinned_session_ids.as_slice());
    let sections: &[zeron_proto::SidebarSection] = prefs.map_or(&[], |p| p.sections.as_slice());
    let mut section_of: HashMap<&str, &str> = HashMap::new();
    for section in sections {
        for id in &section.session_ids {
            section_of.entry(id.as_str()).or_insert(section.id.as_str());
        }
    }
    let rc = RowContext {
        all_spaces: &state.spaces,
        spaces: state.spaces.iter().map(|s| (s.id.as_str(), s)).collect(),
        devices: state.devices.iter().map(|d| (d.id.as_str(), d)).collect(),
        sessions: state
            .sessions
            .iter()
            .map(|s| (s.chat_id.as_str(), s))
            .collect(),
        host_sessions: cx
            .host_sessions
            .values()
            .flatten()
            .map(|s| (s.chat_id.as_str(), s))
            .collect(),
        pinned: pinned_order.iter().map(String::as_str).collect(),
        section_of,
        sidechats: {
            let mut by_source: HashMap<&str, Vec<&Chat>> = HashMap::new();
            for chat in &state.chats {
                if let Some(source) = chat.live_sidechat_source(cx.now) {
                    by_source.entry(source).or_default().push(chat);
                }
            }
            for list in by_source.values_mut() {
                list.sort_by_key(|c| c.created_at);
            }
            by_source
        },
        asking_under: HashSet::new(),
        chat_ids: state.chats.iter().map(|c| c.id.as_str()).collect(),
    };
    let rc = RowContext {
        asking_under: state
            .chats
            .iter()
            .filter(|c| c.child_kind == Some(zeron_proto::ChildKind::Subagent) && !c.archived)
            .filter(|c| {
                let session = rc.sessions.get(c.id.as_str()).copied();
                zeron_proto::view::native_display_status(c, session, cx.now) == ChatIndicator::AwaitingInput
            })
            .filter_map(|c| c.created_by_chat_id.as_deref())
            .collect(),
        ..rc
    };

    let rows: HashMap<String, Arc<SessionRow>> = state
        .chats
        .iter()
        .map(|chat| (chat.id.clone(), build_row(chat, &rc, cx)))
        .collect();

    // Active = not archived, project alive (or projectless).
    let moved = zeron_proto::handoff::moved_copies(
        state.chats.iter().map(zeron_proto::handoff::move_row),
    );
    let mut active: Vec<&Chat> = state
        .chats
        .iter()
        .filter(|c| !c.archived && c.is_top_level())
        .filter(|c| !unstarted_sidechat(c, cx))
        .filter(|c| {
            !moved.contains(c.id.as_str())
                || state.chats.iter().any(|o| {
                    o.created_by_chat_id.as_deref() == Some(c.id.as_str())
                        && !o.archived
                        && o.is_top_level()
                        && !unstarted_sidechat(o, cx)
                        && o.space_id
                            .as_deref()
                            .is_none_or(|id| rc.spaces.contains_key(id))
                })
                || rc.sidechats.get(c.id.as_str()).is_some_and(|sides| {
                    sides
                        .iter()
                        .any(|side| !side.archived && !unstarted_sidechat(side, cx))
                })
        })
        .filter(|c| {
            c.space_id
                .as_deref()
                .is_none_or(|id| rc.spaces.contains_key(id))
        })
        .collect();
    sort_recency(&mut active);
    let row = |chat: &Chat| rows[&chat.id].clone();

    // Front page.
    let active_ids: HashSet<&str> = active.iter().map(|c| c.id.as_str()).collect();
    let parent_of = nest_parents(&active_ids, state);
    let listed: HashSet<&str> = active_ids
        .iter()
        .copied()
        .filter(|id| !parent_of.contains_key(id))
        .collect();
    let view = cx.sidebar;
    let inbox = view.organization == SidebarOrganization::Inbox;
    let mut front_order: Vec<&Chat> = active.clone();
    front_order.sort_by(|a, b| {
        if inbox {
            inbox_key(b)
                .cmp(&inbox_key(a))
                .then_with(|| a.id.cmp(&b.id))
        } else {
            compare_sidebar_rows(
                view.sort,
                view.active_first,
                (rows[&a.id].indicator, a),
                (rows[&b.id].indicator, b),
            )
        }
    });
    let mut nested: HashMap<String, Vec<Arc<SessionRow>>> = HashMap::new();
    for chat in &front_order {
        if let Some(lead) = parent_of.get(chat.id.as_str()) {
            nested
                .entry((*lead).to_owned())
                .or_default()
                .push(row(chat));
        }
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let pinned: Vec<Arc<SessionRow>> = pinned_order
        .iter()
        .filter(|id| listed.contains(id.as_str()) && seen.insert(id.as_str()))
        .map(|id| rows[id].clone())
        .collect();
    let section_views: Vec<SectionView> = sections
        .iter()
        .map(|section| SectionView {
            id: section.id.clone(),
            name: section.name.clone(),
            collapsed: section.collapsed,
            // Members keep their placed order, as on desktop.
            sessions: section
                .session_ids
                .iter()
                .filter(|id| listed.contains(id.as_str()) && !rc.pinned.contains(id.as_str()))
                .filter(|id| rc.section_of.get(id.as_str()) == Some(&section.id.as_str()))
                .filter(|id| seen.insert(id.as_str()))
                .map(|id| rows[id].clone())
                .collect(),
        })
        .collect();
    let (mut settled_chats, unsettled): (Vec<&Chat>, Vec<&Chat>) = front_order
        .iter()
        .copied()
        .filter(|c| {
            listed.contains(c.id.as_str())
                && !rc.pinned.contains(c.id.as_str())
                && !rc.section_of.contains_key(c.id.as_str())
        })
        .partition(|c| inbox && rows[&c.id].settled);
    let recent: Vec<Arc<SessionRow>> = unsettled.iter().map(|c| row(c)).collect();
    settled_chats
        .sort_by_cached_key(|c| std::cmp::Reverse(cx.settled_at(c, rows[&c.id].indicator)));
    let settled: Vec<Arc<SessionRow>> = settled_chats.iter().map(|c| row(c)).collect();
    let mut groups: Vec<FrontGroup> = Vec::new();
    for chat in &unsettled {
        let (id, name) = match view.organization {
            SidebarOrganization::ByProject => {
                match chat.space_id.as_deref().and_then(|id| rc.spaces.get(id)) {
                    Some(space) => (
                        project_key(space),
                        representative_space(&state.spaces, space)
                            .display_name()
                            .to_owned(),
                    ),
                    None => ("chats".to_owned(), "Chats".to_owned()),
                }
            }
            SidebarOrganization::ByDevice => (
                chat.device_id.clone(),
                rc.devices
                    .get(chat.device_id.as_str())
                    .and_then(|d| device_display_name(d))
                    .unwrap_or_else(|| "Unknown device".to_owned()),
            ),
            SidebarOrganization::InOneList | SidebarOrganization::Inbox => break,
        };
        match groups.iter_mut().find(|g| g.id == id) {
            Some(group) => group.sessions.push(row(chat)),
            None => groups.push(FrontGroup {
                id,
                name,
                sessions: vec![row(chat)],
            }),
        }
    }
    let first = match view.organization {
        SidebarOrganization::ByDevice => Some(cx.self_device_id),
        SidebarOrganization::ByProject => Some("chats"),
        SidebarOrganization::InOneList | SidebarOrganization::Inbox => None,
    };
    promote_group(&mut groups, first, |g| Some(g.id.as_str()));

    // Projects (creation order), sessions by recency.
    let mut spaces: Vec<&Space> = state.spaces.iter().collect();
    spaces.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let projects: Vec<ProjectView> = spaces
        .iter()
        .map(|space| {
            let sessions: Vec<Arc<SessionRow>> = active
                .iter()
                .filter(|c| c.space_id.as_deref() == Some(space.id.as_str()))
                .map(|c| row(c))
                .collect();
            let indicator = sessions
                .iter()
                .map(|r| r.indicator)
                .min_by_key(|i| attention_rank(*i))
                .unwrap_or(ChatIndicator::Idle);
            let representative = representative_space(&state.spaces, space);
            ProjectView {
                id: space.id.clone(),
                name: space.display_name().to_owned(),
                path: space.path.clone(),
                color_index: project_color_index(&representative.path),
                device_id: space.device_id.clone(),
                device_name: if is_cloud_device(&space.device_id) {
                    Some(CLOUD_NAME.to_owned())
                } else {
                    rc.devices
                        .get(space.device_id.as_str())
                        .and_then(|d| device_display_name(d))
                },
                device_online: is_cloud_device(&space.device_id)
                    || device_online(&space.device_id, cx.presence, cx.self_device_id, now_ms),
                is_cloud: is_cloud_device(&space.device_id),
                github_repo: space.github_repo.clone(),
                git_detected: space.git_detected,
                created_at_ms: space.created_at.timestamp_millis(),
                group_key: project_key(space),
                group_name: representative.display_name().to_owned(),
                indicator,
                unseen_count: sessions.iter().filter(|r| r.unseen).count() as u32,
                sessions,
            }
        })
        .collect();
    let projectless: Vec<Arc<SessionRow>> = active
        .iter()
        .filter(|c| c.space_id.is_none())
        .map(|c| row(c))
        .collect();

    let mut pull_requests = PullRequestGroups::default();
    for chat in &active {
        let row = row(chat);
        match row.pull_request.as_ref().map(|pr| pr.state) {
            Some(ChangeRequestState::Open) => pull_requests.open.push(row),
            Some(ChangeRequestState::Merged) => pull_requests.merged.push(row),
            Some(ChangeRequestState::Closed) => pull_requests.closed.push(row),
            None => {}
        }
    }

    let mut archived_chats: Vec<&Chat> = state
        .chats
        .iter()
        .filter(|c| c.archived && !c.is_system())
        .collect();
    sort_recency(&mut archived_chats);
    let archived: Vec<Arc<SessionRow>> = archived_chats.iter().map(|c| row(c)).collect();

    let mut children: HashMap<String, Vec<Arc<SessionRow>>> = HashMap::new();
    let mut child_chats: Vec<&Chat> = state
        .chats
        .iter()
        .filter(|c| c.created_by_chat_id.is_some())
        .collect();
    sort_recency(&mut child_chats);
    for chat in child_chats {
        if let Some(parent) = &chat.created_by_chat_id {
            children.entry(parent.clone()).or_default().push(row(chat));
        }
    }

    let (cloud_machines, mut devices): (Vec<DeviceView>, Vec<DeviceView>) = state
        .devices
        .iter()
        .map(|device| DeviceView {
            id: device.id.clone(),
            name: device_display_name(device).unwrap_or_else(|| "Unknown device".to_owned()),
            platform: device.platform.clone(),
            online: device_online(&device.id, cx.presence, cx.self_device_id, now_ms),
            last_seen_ms: cx
                .presence
                .get(&device.id)
                .copied()
                .or_else(|| device.last_seen_at.map(|t| t.timestamp_millis())),
            version: device.version.clone(),
            capabilities: device.capabilities.clone(),
            is_execution_host: is_execution_host(device),
            is_self: device.id == cx.self_device_id,
            session_count: active.iter().filter(|c| c.device_id == device.id).count() as u32,
        })
        // Cloud's per-session machines aren't devices to pick or list; Cloud
        // is offered on its own.
        .partition(|device| {
            device
                .capabilities
                .iter()
                .any(|c| c == zeron_proto::CLOUD_SESSION_CAPABILITY)
        });
    devices.sort_by(|a, b| {
        b.is_execution_host
            .cmp(&a.is_execution_host)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let tasks = super::tasks::derive(state, &rows, &devices, cx);
    let today = super::today::derive(state, &rows, &devices, cx);
    let mut snapshot = WorkspaceSnapshot {
        revision: 0,
        computed_at_ms: now_ms,
        pins_ready: prefs.is_some(),
        synced: cx.synced,
        front: FrontPage {
            pinned,
            sections: section_views,
            recent,
            groups,
            settled,
            nested,
        },
        projects,
        projectless,
        pull_requests,
        archived,
        devices,
        cloud_machines,
        tasks,
        today,
        sessions: rows,
        children,
        content_hash: 0,
    };
    snapshot.content_hash = snapshot_hash(&snapshot);
    snapshot
}

fn snapshot_hash(s: &WorkspaceSnapshot) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let ids = |h: &mut std::collections::hash_map::DefaultHasher, rows: &[Arc<SessionRow>]| {
        rows.len().hash(h);
        for row in rows {
            row.revision.hash(h);
        }
    };
    s.pins_ready.hash(&mut h);
    s.synced.hash(&mut h);
    ids(&mut h, &s.front.pinned);
    for section in &s.front.sections {
        section.id.hash(&mut h);
        section.name.hash(&mut h);
        section.collapsed.hash(&mut h);
        ids(&mut h, &section.sessions);
    }
    ids(&mut h, &s.front.recent);
    ids(&mut h, &s.front.settled);
    for group in &s.front.groups {
        group.id.hash(&mut h);
        group.name.hash(&mut h);
        ids(&mut h, &group.sessions);
    }
    let mut nested: Vec<_> = s.front.nested.iter().collect();
    nested.sort_by_key(|(lead, _)| *lead);
    for (lead, rows) in nested {
        lead.hash(&mut h);
        ids(&mut h, rows);
    }
    for project in &s.projects {
        project.id.hash(&mut h);
        project.name.hash(&mut h);
        project.path.hash(&mut h);
        project.color_index.hash(&mut h);
        project.group_key.hash(&mut h);
        project.group_name.hash(&mut h);
        project.device_name.hash(&mut h);
        project.device_online.hash(&mut h);
        project.is_cloud.hash(&mut h);
        project.github_repo.hash(&mut h);
        project.git_detected.hash(&mut h);
        ids(&mut h, &project.sessions);
    }
    ids(&mut h, &s.projectless);
    ids(&mut h, &s.archived);
    for device in s.devices.iter().chain(&s.cloud_machines) {
        device.hash(&mut h);
    }
    format!("{:?}{:?}", s.tasks, s.today).hash(&mut h);
    let mut all: Vec<(&String, u64)> = s.sessions.iter().map(|(k, v)| (k, v.revision)).collect();
    all.sort();
    all.hash(&mut h);
    h.finish()
}

impl Hash for DeviceView {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.id.hash(h);
        self.name.hash(h);
        self.platform.hash(h);
        self.online.hash(h);
        self.version.hash(h);
        self.capabilities.hash(h);
        self.is_execution_host.hash(h);
        self.session_count.hash(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels() {
        let now = 10 * 86_400_000;
        assert_eq!(relative_time_label(now - 59_000, now), "now");
        assert_eq!(relative_time_label(now + 5_000, now), "now");
        assert_eq!(relative_time_label(now - 34 * 60_000, now), "34m");
        assert_eq!(relative_time_label(now - 4 * 3_600_000 - 1, now), "4h");
        assert_eq!(relative_time_label(now - 2 * 86_400_000, now), "2d");
    }

    #[test]
    fn cloud_projects_and_sessions_read_as_cloud_and_its_machines_arent_devices() {
        let state: WorkspaceState = serde_json::from_value(serde_json::json!({
            "devices": [
                {"id": "mac", "name": "Studio", "platform": "macos", "lastSeenAt": null},
                {"id": "cloud-s1", "name": "Cloud session", "platform": "linux",
                 "lastSeenAt": null, "capabilities": ["cloud-session"]}
            ],
            "spaces": [
                {"id": "web", "deviceId": "cloud-acct", "path": "/home/user/web",
                 "githubRepo": "acme/web", "gitDetected": true,
                 "createdAt": "2026-10-19T12:00:00Z"}
            ],
            "chats": [
                {"id": "c", "deviceId": "cloud-s1", "spaceId": "web", "archived": false,
                 "createdAt": "2026-10-19T12:00:00Z"},
                {"id": "src", "deviceId": "mac", "archived": false,
                 "createdAt": "2026-10-19T12:00:00Z",
                 "moved": {"state": "moved", "deviceId": "mini", "device": "Mac mini", "chatId": "next"}},
                {"id": "next", "deviceId": "mini", "archived": false,
                 "createdAt": "2026-10-19T12:00:00Z"}
            ],
            "sessions": []
        }))
        .unwrap();
        let presence = HashMap::new();
        let snapshot = derive(
            &state,
            None,
            &DeriveContext {
                self_device_id: "phone",
                now: Utc::now(),
                presence: &presence,
                change_requests: &[],
                host_sessions: &Default::default(),
                asks: &HashMap::new(),
                send_states: &HashMap::new(),
                synced: true,
                settle_days: &HashMap::new(),
                sidebar: SidebarView::default(),
                today_refresh: TodayRefresh::default(),
                today_runs: &HashMap::new(),
                accounts: &HashMap::new(),
                today_prs: &HashMap::new(),
                previous: None,
            },
        );
        let project = &snapshot.projects[0];
        assert!(project.is_cloud && project.device_online);
        assert_eq!(project.device_name.as_deref(), Some("Cloud"));
        let row = &project.sessions[0];
        assert!(
            row.is_cloud && row.device_online,
            "a send wakes the machine"
        );
        assert_eq!(row.device_name.as_deref(), Some("Cloud"));
        let devices: Vec<&str> = snapshot.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(devices, ["mac"]);
        // Unlisted, but its chats still read what it can do.
        let machine = snapshot.device("cloud-s1").expect("a Cloud machine is still found by id");
        assert_eq!(machine.capabilities, ["cloud-session"]);
        assert_eq!(snapshot.projectless.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["next"]);
        let copy = snapshot.session("src").expect("a moved copy still has its row");
        assert_eq!(copy.move_chat_id.as_deref(), Some("next"));
        assert_eq!(copy.move_composer_note.as_deref(), Some("Continues on Mac mini"));
    }

    #[test]
    fn delegated_chats_join_the_spawns_with_where_and_what_they_run_on() {
        use crate::subagents::{SubagentOrigin, SubagentState, all_subagents};
        use zeron_proto::{ChildKind, Session, SessionStatus, SessionWaiting, WaitingKind, WaitingOn};
        let now = chrono::Utc::now();
        let chat = |id: &str, device: &str, parent: Option<&str>, kind: Option<ChildKind>| -> zeron_proto::Chat {
            serde_json::from_value(serde_json::json!({
                "id": id, "deviceId": device, "title": id, "archived": false,
                "createdByChatId": parent, "childKind": kind, "createdAt": now,
                "config": { "harness": "codex", "model": "gpt-5", "reasoning": null, "sandbox": "workspace-write" },
            }))
            .unwrap()
        };
        let session = |id: &str, device: &str, status: SessionStatus, waiting| Session {
            last_turn_outcome: None,
            terminal_activity: None,
            last_completed_turn: None,
            chat_id: id.into(),
            device_id: device.into(),
            status,
            started_at: Some(now),
            updated_at: now,
            running_subagents: 0,
            running_subagent_models: Vec::new(),
            held_by_subagents: false,
            compacting: false,
            compact_plan: None,
            compact_hold: None,
            background_tasks: Vec::new(),
            waiting,
            blocked_on_wait: false,
            goal: None,
        };
        let device = |id: &str, name: &str| -> zeron_proto::Device {
            serde_json::from_value(serde_json::json!({ "id": id, "name": name, "platform": "macos" })).unwrap()
        };
        let mut waits_on = WaitingOn::runtime("t1", WaitingKind::SubagentChat, "Fix the parser");
        waits_on.device_id = Some("mini".into());
        waits_on.harness = Some(zeron_proto::HarnessId::Codex);
        let state = WorkspaceState {
            chats: vec![
                chat("parent", "mac", None, None),
                chat("work", "mini", Some("parent"), Some(ChildKind::Subagent)),
                chat("side", "mac", Some("parent"), Some(ChildKind::Side)),
            ],
            devices: vec![device("mac", "MacBook"), device("mini", "Mac mini")],
            sessions: vec![
                session(
                    "parent",
                    "mac",
                    SessionStatus::Idle,
                    Some(SessionWaiting { since: now, on: vec![waits_on] }),
                ),
                session("work", "mini", SessionStatus::Working, None),
            ],
            spaces: Vec::new(),
            tasks: Vec::new(),
        };
        let derive = |state: &WorkspaceState| {
            super::derive(
                state,
                None,
                &DeriveContext {
                    self_device_id: "phone",
                    now,
                    presence: &HashMap::new(),
                    change_requests: &[],
                    host_sessions: &Default::default(),
                    asks: &HashMap::new(),
                    send_states: &HashMap::new(),
                    synced: true,
                    settle_days: &HashMap::new(),
                    sidebar: SidebarView::default(),
                    today_refresh: TodayRefresh::default(),
                    today_runs: &HashMap::new(),
                    accounts: &HashMap::new(),
                    today_prs: &HashMap::new(),
                    previous: None,
                },
            )
        };
        let snapshot = derive(&state);
        let row = snapshot.session("parent").unwrap();
        assert_eq!(row.indicator, ChatIndicator::Waiting);
        assert_eq!(row.waiting_on, ["Codex · Mac mini · Fix the parser"]);
        let listed = all_subagents(&[], "parent", &snapshot);
        assert_eq!(listed.len(), 1, "the person's side chat isn't one");
        assert_eq!(listed[0].state, SubagentState::Running);
        assert_eq!(
            listed[0].origin,
            SubagentOrigin::Delegated {
                chat_id: "work".into(),
                device_id: "mini".into(),
                device_name: Some("Mac mini".into()),
                harness: Some("codex".into()),
                asks: false,
            }
        );
        // It asks the person: its parent, waiting, says so.
        let mut state = state;
        state.sessions[1].status = SessionStatus::AwaitingInput;
        let snapshot = derive(&state);
        assert_eq!(snapshot.session("parent").unwrap().indicator, ChatIndicator::AwaitingInput);
        // At work, it's its own to look at first.
        state.sessions[0].status = SessionStatus::Working;
        state.sessions[0].waiting = None;
        let snapshot = derive(&state);
        assert_eq!(snapshot.session("parent").unwrap().indicator, ChatIndicator::Working);
        // Blocked on another chat mid-turn: Waiting, its turn running.
        state.sessions[0].blocked_on_wait = true;
        state.sessions[1].status = SessionStatus::Working;
        let snapshot = derive(&state);
        let row = snapshot.session("parent").unwrap();
        assert_eq!(row.indicator, ChatIndicator::Waiting);
        assert!(row.waiting_on.is_empty() && row.waiting_since_ms.is_some());
    }
}

