use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

use zeron_proto::{Chat, CheckoutDiff, DiffFileSummary};

use crate::EngineError;
use crate::change_requests::{common_dir, git_config_files, user_git_dir};
use crate::doc_host::EdgeConfig;
use crate::fs_watch::{FsWatch, FsWatchHub};
use crate::repos::{CheckoutIdentity, Repos};
use crate::workspace_host::WorkspaceHost;

mod git_status;
mod turn_snapshot;

pub(crate) use turn_snapshot::{SEE_EVERY_EDIT, copy_index};
pub use turn_snapshot::{TreeSnapshot, snapshot_tree};

pub const MAX_PATCH_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_DIFF_SOURCE_BYTES: usize = 2 * 1024 * 1024;
const WATCH_DEBOUNCE: Duration = Duration::from_millis(500);
const REPAIR_INTERVAL: Duration = Duration::from_secs(120);
const INTEREST_LINGER: Duration = Duration::from_secs(30);
const CAPTURE_GATE_HOLD: Duration = Duration::from_secs(10);
const MAX_WATCH_DIRS: usize = 8_000;
const EMPTY_TREE_SHA: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSidecar {
    pub chat_id: String,
    pub device_id: String,
    pub checkout_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub patch: String,
    pub files: Vec<DiffFileSummary>,
    pub additions: u32,
    pub deletions: u32,
    pub truncated: bool,
    pub published_at: i64,
}

#[derive(Debug, Clone)]
pub struct DiffSnapshot {
    pub git_status: Option<(Vec<zeron_proto::GitFileStatus>, bool)>,
    pub branch: String,
    pub head_sha: Option<String>,
    pub patch: String,
    pub files: Vec<DiffFileSummary>,
    pub additions: u32,
    pub deletions: u32,
    pub truncated: bool,
    pub checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileTextPair {
    pub old_text: Option<String>,
    pub new_text: Option<String>,
    pub old_content_hash: Option<String>,
    pub new_content_hash: Option<String>,
    pub binary: bool,
    pub truncated: bool,
}

struct CheckoutEntry {
    identity: CheckoutIdentity,
    chats: Mutex<Vec<Chat>>,
    checksum: Mutex<Option<String>>,
    orphaned_since: Mutex<Option<std::time::Instant>>,
    skipped_while_orphaned: AtomicBool,
    cancel: CancellationToken,
    kick_tx: mpsc::UnboundedSender<()>,
    watchers: Mutex<Vec<FsWatch>>,
    watched_whole: AtomicBool,
    ignored: Arc<IgnoredFolders>,
    captured: Mutex<Option<String>>,
    #[cfg(test)]
    captures: std::sync::atomic::AtomicUsize,
}

/// The folders of a watched checkout Git ignores whole: what happens below them
/// is in no diff, and a build writes there all the time.
#[derive(Default)]
struct IgnoredFolders {
    folders: Mutex<HashSet<PathBuf>>,
    learned_at: Mutex<Option<String>>,
}

impl IgnoredFolders {
    fn below(folders: &HashSet<PathBuf>, path: &Path) -> bool {
        path.ancestors().skip(1).any(|dir| folders.contains(dir))
    }

    fn hide(&self, event: &notify::Event) -> bool {
        let folders = lock(&self.folders);
        !event.need_rescan()
            && !event.paths.is_empty()
            && event.paths.iter().all(|path| Self::below(&folders, path))
    }

    /// Asks Git again when the answer may have changed. Returns whether a
    /// folder is no longer ignored, so events in it were missed until now.
    async fn refresh(&self, identity: &CheckoutIdentity, state: &CheckoutState) -> bool {
        let known = lock(&self.folders).clone();
        let spelled = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let watched = spelled(&identity.root);
        let fresh = lock(&self.learned_at).as_ref() == Some(&state.head);
        let listed = |path: PathBuf| Self::below(&known, &watched.join(path));
        if fresh && !state.paths().any(listed) {
            return false;
        }
        *lock(&self.learned_at) = Some(state.head.clone());
        let mut folders = ignored_folders(&identity.root, &watched)
            .await
            .unwrap_or_default();
        // A commit shows in the Git folder, wherever that lies.
        let git_dir = spelled(&identity.git_dir);
        folders.retain(|folder| !git_dir.starts_with(folder));
        let missed = !known.is_subset(&folders);
        *lock(&self.folders) = folders;
        missed
    }
}

async fn ignored_folders(root: &Path, watched: &Path) -> Result<HashSet<PathBuf>, EngineError> {
    // `ls-files --ignored --directory` also names a folder whose files merely
    // all happen to be ignored; this mode names those a pattern matches.
    let listed = capture_git(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored=matching",
            "--untracked-files=normal",
        ],
        2 * 1024 * 1024,
    )
    .await?;
    Ok(listed
        .stdout
        .split_inclusive(|byte| *byte == 0)
        .filter_map(|record| {
            let folder = record.strip_prefix(b"!! ")?.strip_suffix(b"/\0")?;
            Some(watched.join(path_argument(folder)))
        })
        .collect())
}

#[derive(Debug, Clone)]
pub struct TurnSnapshot {
    pub root: PathBuf,
    pub tree: TreeSnapshot,
    pub at: chrono::DateTime<chrono::Utc>,
}

struct DiffSyncInner {
    repos: Repos,
    workspace: WorkspaceHost,
    device_id: String,
    edge: Option<EdgeConfig>,
    http: reqwest::Client,
    entries: Mutex<HashMap<String, Arc<CheckoutEntry>>>,
    reconcile_gate: tokio::sync::Mutex<()>,
    capture_gate: tokio::sync::Mutex<()>,
    identities: Mutex<HashMap<String, CheckoutIdentity>>,
    orphan_grace: Duration,
    diffs_tx: watch::Sender<Vec<CheckoutDiff>>,
    statuses_tx: watch::Sender<Vec<zeron_proto::CheckoutGitStatus>>,
    turn_trees: Mutex<HashMap<String, TurnSnapshot>>,
    cancel: CancellationToken,
    supervisor: Mutex<Option<tokio::task::JoinHandle<()>>>,
    interest: Mutex<HashMap<String, Interest>>,
    interest_linger: Duration,
    interest_changed: Arc<Notify>,
    discard_lock: tokio::sync::Mutex<()>,
    sync_listener: std::sync::OnceLock<SyncListener>,
}

pub type SyncListener = Arc<dyn Fn(&Path) + Send + Sync>;

#[derive(Default)]
struct Interest {
    holders: usize,
    released_at: Option<Instant>,
}

pub struct ChatInterest {
    inner: Weak<DiffSyncInner>,
    chat_id: String,
}

impl Drop for ChatInterest {
    fn drop(&mut self) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        {
            let mut interest = lock(&inner.interest);
            let Some(state) = interest.get_mut(&self.chat_id) else {
                return;
            };
            state.holders = state.holders.saturating_sub(1);
            if state.holders > 0 {
                return;
            }
            state.released_at = Some(Instant::now());
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let notify = inner.interest_changed.clone();
            let linger = inner.interest_linger;
            runtime.spawn(async move {
                tokio::time::sleep(linger + Duration::from_millis(50)).await;
                notify.notify_one();
            });
        }
    }
}

fn interested_chats(inner: &DiffSyncInner) -> HashSet<String> {
    let mut interest = lock(&inner.interest);
    interest.retain(|_, state| {
        state.holders > 0
            || state
                .released_at
                .is_some_and(|at| at.elapsed() < inner.interest_linger)
    });
    interest.keys().cloned().collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct CheckoutDiffSync {
    inner: Arc<DiffSyncInner>,
}

impl CheckoutDiffSync {
    pub fn start(
        repos: Repos,
        workspace: WorkspaceHost,
        device_id: &str,
        edge: Option<EdgeConfig>,
    ) -> Self {
        Self::start_with_orphan_grace(repos, workspace, device_id, edge, REPAIR_INTERVAL)
    }

    #[doc(hidden)]
    pub fn start_with_orphan_grace(
        repos: Repos,
        workspace: WorkspaceHost,
        device_id: &str,
        edge: Option<EdgeConfig>,
        orphan_grace: Duration,
    ) -> Self {
        Self::start_with_timings(
            repos,
            workspace,
            device_id,
            edge,
            orphan_grace,
            INTEREST_LINGER,
        )
    }

    #[doc(hidden)]
    pub fn start_with_timings(
        repos: Repos,
        workspace: WorkspaceHost,
        device_id: &str,
        edge: Option<EdgeConfig>,
        orphan_grace: Duration,
        interest_linger: Duration,
    ) -> Self {
        let (diffs_tx, _) = watch::channel(Vec::new());
        turn_snapshot::sweep_stale_stores(repos.data_dir());
        let sync = Self {
            inner: Arc::new(DiffSyncInner {
                repos,
                workspace: workspace.clone(),
                device_id: device_id.to_string(),
                edge,
                http: reqwest::Client::new(),
                entries: Mutex::new(HashMap::new()),
                reconcile_gate: tokio::sync::Mutex::new(()),
                capture_gate: tokio::sync::Mutex::new(()),
                identities: Mutex::new(HashMap::new()),
                orphan_grace,
                diffs_tx,
                statuses_tx: watch::channel(Vec::new()).0,
                turn_trees: Mutex::new(HashMap::new()),
                cancel: CancellationToken::new(),
                supervisor: Mutex::new(None),
                interest: Mutex::new(HashMap::new()),
                interest_linger,
                interest_changed: Arc::new(Notify::new()),
                discard_lock: tokio::sync::Mutex::new(()),
                sync_listener: std::sync::OnceLock::new(),
            }),
        };
        let task = tokio::spawn(diff_sync_task(
            Arc::downgrade(&sync.inner),
            workspace.watch_chats(),
            sync.inner.interest_changed.clone(),
            sync.inner.cancel.clone(),
        ));
        *lock(&sync.inner.supervisor) = Some(task);
        sync
    }

    pub fn set_sync_listener(&self, listener: SyncListener) {
        let _ = self.inner.sync_listener.set(listener);
    }

    /// Stop the sync graph and wait for the supervisor to exit. Per-entry
    /// tasks observe the same token, so an in-flight `sync_entry` drops its
    /// sidecar POST instead of finishing it under a replaced runtime.
    /// Idempotent.
    pub async fn shutdown(&self) {
        self.inner.cancel.cancel();
        let task = lock(&self.inner.supervisor).take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    pub fn watch_diffs(&self) -> watch::Receiver<Vec<CheckoutDiff>> {
        self.inner.diffs_tx.subscribe()
    }

    pub fn watch_git_statuses(&self) -> watch::Receiver<Vec<zeron_proto::CheckoutGitStatus>> {
        self.inner.statuses_tx.subscribe()
    }

    pub async fn reconcile_now(&self) {
        let chats = self.inner.workspace.watch_chats().borrow().clone();
        reconcile(&self.inner, chats, false).await;
    }

    #[doc(hidden)]
    pub async fn repair_now(&self) {
        let chats = self.inner.workspace.watch_chats().borrow().clone();
        reconcile(&self.inner, chats, true).await;
        self.sync_all();
    }

    #[doc(hidden)]
    pub fn tracked_checkouts(&self) -> Vec<(PathBuf, usize)> {
        let mut tracked: Vec<(PathBuf, usize)> = lock(&self.inner.entries)
            .values()
            .map(|entry| {
                let live = lock(&entry.watchers).iter().filter(|w| w.is_live()).count();
                (entry.identity.root.clone(), live)
            })
            .collect();
        tracked.sort();
        tracked
    }

    pub fn retain_chat(&self, chat_id: &str) -> ChatInterest {
        let first = {
            let mut interest = lock(&self.inner.interest);
            let state = interest.entry(chat_id.to_string()).or_default();
            state.holders += 1;
            let lapsed = state
                .released_at
                .take()
                .is_none_or(|at| at.elapsed() >= self.inner.interest_linger);
            state.holders == 1 && lapsed
        };
        if first {
            self.inner.interest_changed.notify_one();
        }
        ChatInterest {
            inner: Arc::downgrade(&self.inner),
            chat_id: chat_id.to_string(),
        }
    }

    pub(crate) fn retain_checkout(&self, root: &Path) -> Vec<ChatInterest> {
        let Ok(root) = std::fs::canonicalize(root) else {
            return Vec::new();
        };
        let chats = self.inner.workspace.watch_chats().borrow().clone();
        chats
            .iter()
            .filter(|chat| chat.device_id == self.inner.device_id && !chat.archived)
            .filter(|chat| {
                chat.cwd
                    .as_deref()
                    .and_then(|cwd| std::fs::canonicalize(cwd).ok())
                    .is_some_and(|cwd| cwd.starts_with(&root))
            })
            .map(|chat| self.retain_chat(&chat.id))
            .collect()
    }

    pub fn sync_all(&self) {
        for entry in lock(&self.inner.entries).values() {
            let _ = entry.kick_tx.send(());
        }
    }

    pub fn note_turn_start(&self, chat_id: &str, cwd: &str) {
        let inner = Arc::downgrade(&self.inner);
        let chat_id = chat_id.to_string();
        let cwd = PathBuf::from(cwd);
        tokio::spawn(async move {
            let Some(inner) = inner.upgrade() else { return };
            let work_tree = inner
                .workspace
                .chat(&chat_id)
                .ok()
                .flatten()
                .and_then(|chat| {
                    chat.live_work_tree()
                        .map(|work_tree| PathBuf::from(&work_tree.path))
                });
            let cwd = work_tree.unwrap_or(cwd);
            let identity = match inner.repos.checkout_identity(&cwd).await {
                Ok(identity) => identity,
                Err(_) => {
                    lock(&inner.turn_trees).remove(&chat_id);
                    return;
                }
            };
            match snapshot_tree(&inner.repos, &identity.root).await {
                Ok(tree) => {
                    lock(&inner.turn_trees).insert(
                        chat_id,
                        TurnSnapshot {
                            root: identity.root,
                            tree,
                            at: chrono::Utc::now(),
                        },
                    );
                }
                Err(err) => {
                    lock(&inner.turn_trees).remove(&chat_id);
                    tracing::debug!(chat = %chat_id, error = %err,
                        "diff-sync: turn snapshot failed");
                }
            }
        });
    }

    /// The worktree came after the turn began: its `head` tree stands in for turn start.
    pub fn note_turn_moved(&self, chat_id: &str, root: &Path, head: &str) {
        let inner = Arc::downgrade(&self.inner);
        let chat_id = chat_id.to_string();
        let root = root.to_path_buf();
        let head = head.to_string();
        tokio::spawn(async move {
            let Some(inner) = inner.upgrade() else { return };
            let Ok(identity) = inner.repos.checkout_identity(&root).await else {
                return;
            };
            let Some(at) = lock(&inner.turn_trees)
                .get(&chat_id)
                .filter(|turn| turn.root != identity.root)
                .map(|turn| turn.at)
            else {
                return;
            };
            match turn_snapshot::commit_snapshot(&inner.repos, &identity.root, &head).await {
                Ok(tree) => {
                    lock(&inner.turn_trees).insert(
                        chat_id,
                        TurnSnapshot {
                            root: identity.root,
                            tree,
                            at,
                        },
                    );
                }
                Err(err) => {
                    tracing::debug!(chat = %chat_id, error = %err,
                        "diff-sync: moved turn snapshot failed");
                }
            }
        });
    }

    /// The recorded turn-start snapshot for a chat, if any turn dispatched
    /// since boot.
    pub fn turn_snapshot(&self, chat_id: &str) -> Option<TurnSnapshot> {
        lock(&self.inner.turn_trees).get(chat_id).cloned()
    }

    pub async fn discard_working_tree(
        &self,
        identity: &CheckoutIdentity,
        expected_checksum: &str,
    ) -> Result<DiffSnapshot, EngineError> {
        let entry = lock(&self.inner.entries).get(&identity.id).cloned();
        let inner = self.inner.clone();
        let expected_checksum = expected_checksum.to_owned();
        let Some(entry) = entry else {
            let root = identity.root.clone();
            return tokio::spawn(async move {
                let _guard = inner.discard_lock.lock().await;
                discard_working_tree(&inner.repos, &root, &expected_checksum).await
            })
            .await
            .map_err(|error| EngineError::Other(format!("discard task failed: {error}")))?;
        };
        tokio::spawn(async move {
            let _guard = inner.discard_lock.lock().await;
            let result =
                discard_working_tree(&inner.repos, &entry.identity.root, &expected_checksum).await;

            sync_entry(&inner, &entry).await;
            let _ = entry.kick_tx.send(());
            result
        })
        .await
        .map_err(|error| EngineError::Other(format!("discard task failed: {error}")))?
    }
}

async fn resolve_identity(
    inner: &Arc<DiffSyncInner>,
    cwd: &str,
    fresh: bool,
) -> Option<CheckoutIdentity> {
    if !fresh && let Some(identity) = lock(&inner.identities).get(cwd).cloned() {
        return Some(identity);
    }
    match inner.repos.checkout_identity(Path::new(cwd)).await {
        Ok(identity) => {
            lock(&inner.identities).insert(cwd.to_string(), identity.clone());
            Some(identity)
        }
        Err(err) => {
            if !Path::new(cwd).exists() {
                lock(&inner.identities).remove(cwd);
                tracing::debug!(cwd = %cwd, error = %err, "diff-sync: checkout gone");
                return None;
            }
            let cached = lock(&inner.identities).get(cwd).cloned();
            match &cached {
                Some(_) => tracing::debug!(cwd = %cwd, error = %err,
                    "diff-sync: identity resolve failed; keeping memoized identity"),
                None => tracing::debug!(cwd = %cwd, error = %err, "diff-sync: not a checkout"),
            }
            cached
        }
    }
}

async fn reconcile(inner: &Arc<DiffSyncInner>, chats: Vec<Chat>, fresh: bool) {
    let _gate = inner.reconcile_gate.lock().await;
    let mut groups: HashMap<String, (CheckoutIdentity, Vec<Chat>)> = HashMap::new();
    let mut resolved: HashMap<String, Option<CheckoutIdentity>> = HashMap::new();
    let interested = interested_chats(inner);
    let mut inactive: HashSet<String> = HashSet::new();
    for chat in chats {
        if chat.device_id != inner.device_id {
            continue;
        }
        if !interested.contains(&chat.id) {
            inactive.insert(chat.id);
            continue;
        }
        let Some(cwd) = chat.work_path().map(str::to_owned) else {
            continue;
        };
        let identity = match resolved.get(&cwd) {
            Some(identity) => identity.clone(),
            None => {
                let identity = resolve_identity(inner, &cwd, fresh).await;
                resolved.insert(cwd.clone(), identity.clone());
                identity
            }
        };
        let Some(identity) = identity else {
            continue;
        };
        if chat.checkout_id.as_deref() != Some(identity.id.as_str())
            && let Err(err) = inner.workspace.set_chat_checkout(&chat.id, &identity.id)
        {
            tracing::debug!(chat = %chat.id, error = %err, "diff-sync: checkoutId write failed");
        }
        groups
            .entry(identity.id.clone())
            .or_insert_with(|| (identity, Vec::new()))
            .1
            .push(chat);
    }
    {
        let current = inner.workspace.watch_chats();
        let current = current.borrow();
        let live: HashSet<&str> = current
            .iter()
            .filter(|chat| !chat.archived || interested.contains(&chat.id))
            .map(|chat| chat.id.as_str())
            .collect();
        lock(&inner.turn_trees).retain(|chat_id, _| live.contains(chat_id.as_str()));
    }

    let removed: Vec<String> = {
        let now = std::time::Instant::now();
        let mut entries = lock(&inner.entries);
        let mut removed = Vec::new();
        for (id, entry) in entries.iter() {
            if groups.contains_key(id) {
                let was_orphaned = lock(&entry.orphaned_since).take().is_some();
                if was_orphaned && entry.skipped_while_orphaned.swap(false, Ordering::AcqRel) {
                    let _ = entry.kick_tx.send(());
                }
                continue;
            }
            let inactive_away = {
                let held = lock(&entry.chats);
                !held.is_empty() && held.iter().all(|chat| inactive.contains(&chat.id))
            };
            if inactive_away {
                removed.push(id.clone());
                continue;
            }
            let mut orphaned = lock(&entry.orphaned_since);
            match *orphaned {
                None => *orphaned = Some(now),
                Some(since) if now.duration_since(since) >= inner.orphan_grace => {
                    removed.push(id.clone());
                }
                Some(_) => {}
            }
        }
        for id in &removed {
            if let Some(entry) = entries.remove(id) {
                entry.cancel.cancel();
            }
        }
        removed
    };
    if !removed.is_empty() {
        publish_watch(inner);
    }

    for (checkout_id, (identity, chats)) in groups {
        let existing = lock(&inner.entries).get(&checkout_id).cloned();
        match existing {
            Some(entry) => {
                let has_new = {
                    let mut held = lock(&entry.chats);
                    let previous: HashSet<String> = held.iter().map(|c| c.id.clone()).collect();
                    let has_new = chats.iter().any(|c| !previous.contains(&c.id));
                    *held = chats;
                    has_new
                };
                if has_new {
                    let _ = entry.kick_tx.send(());
                }
            }
            None => add_entry(inner, identity, chats),
        }
    }
}

fn exceeds_watch_budget(root: &Path) -> bool {
    let mut queue = std::collections::VecDeque::from([root.to_path_buf()]);
    let mut seen = 0usize;
    while let Some(dir) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                seen += 1;
                if seen > MAX_WATCH_DIRS {
                    return true;
                }
                queue.push_back(entry.path());
            }
        }
    }
    false
}

fn watch_targets(identity: &CheckoutIdentity) -> Vec<PathBuf> {
    let mut targets = Vec::new();
    let root_fits = !exceeds_watch_budget(&identity.root);
    if root_fits {
        targets.push(identity.root.clone());
    } else {
        tracing::info!(path = %identity.root.display(),
            "diff-sync: tree too large to watch live; watching the git dir, edits ride the repair tick");
    }
    let git_covered = root_fits && identity.git_dir.starts_with(&identity.root);
    if !git_covered && !exceeds_watch_budget(&identity.git_dir) {
        targets.push(identity.git_dir.clone());
    }
    // A linked worktree reads `info/exclude` and `info/attributes` of the main checkout.
    let common = common_dir(&identity.git_dir);
    if common != identity.git_dir
        && let Ok(info) = std::fs::canonicalize(common.join("info"))
    {
        targets.push(info);
    }
    targets
}

fn add_entry(inner: &Arc<DiffSyncInner>, identity: CheckoutIdentity, chats: Vec<Chat>) {
    let (kick_tx, kick_rx) = mpsc::unbounded_channel();
    let entry = Arc::new(CheckoutEntry {
        identity,
        chats: Mutex::new(chats),
        checksum: Mutex::new(None),
        orphaned_since: Mutex::new(None),
        skipped_while_orphaned: AtomicBool::new(false),
        cancel: inner.cancel.child_token(),
        kick_tx: kick_tx.clone(),
        watchers: Mutex::new(Vec::new()),
        watched_whole: AtomicBool::new(false),
        ignored: Arc::default(),
        captured: Mutex::new(None),
        #[cfg(test)]
        captures: Default::default(),
    });
    lock(&inner.entries).insert(entry.identity.id.clone(), entry.clone());
    tokio::spawn(entry_task(
        Arc::downgrade(inner),
        Arc::downgrade(&entry),
        kick_rx,
        entry.cancel.clone(),
    ));
    let _ = kick_tx.send(());

    let weak = Arc::downgrade(&entry);
    tokio::task::spawn_blocking(move || {
        let Some(entry) = weak.upgrade() else {
            return;
        };
        let (watchers, whole) = build_watchers(
            &FsWatchHub::global(),
            &entry.identity,
            &entry.ignored,
            &kick_tx,
        );
        *lock(&entry.watchers) = watchers;
        entry.watched_whole.store(whole, Ordering::Release);
    });
}

fn build_watchers(
    hub: &Arc<FsWatchHub>,
    identity: &CheckoutIdentity,
    ignored: &Arc<IgnoredFolders>,
    kick_tx: &mpsc::UnboundedSender<()>,
) -> (Vec<FsWatch>, bool) {
    let mut watchers = Vec::new();
    let targets = watch_targets(identity);
    let covers = |path: &Path| targets.iter().any(|target| path.starts_with(target));
    let whole = covers(&identity.root) && covers(&identity.git_dir);
    for target in targets {
        let tx = kick_tx.clone();
        let ignored = ignored.clone();
        watchers.push(
            hub.watch(&target, notify::RecursiveMode::Recursive, move |event| {
                if !is_checkout_change(event) || ignored.hide(event) {
                    return;
                }
                if event
                    .paths
                    .iter()
                    .any(|path| path.ends_with(".gitignore") || path.ends_with("info/exclude"))
                {
                    *lock(&ignored.learned_at) = None;
                }
                let _ = tx.send(());
            }),
        );
    }
    (watchers, whole)
}

fn is_checkout_change(event: &notify::Event) -> bool {
    // With `core.fsmonitor` every `git status` leaves a file there.
    let own = |path: &PathBuf| path.iter().any(|part| part == "fsmonitor--daemon");
    !matches!(event.kind, notify::EventKind::Access(_))
        && (event.paths.is_empty() || !event.paths.iter().all(own))
}

async fn entry_task(
    inner: Weak<DiffSyncInner>,
    entry: Weak<CheckoutEntry>,
    mut kick_rx: mpsc::UnboundedReceiver<()>,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            kick = kick_rx.recv() => if kick.is_none() { return },
        }
        loop {
            let kick = tokio::select! {
                _ = cancel.cancelled() => return,
                kick = tokio::time::timeout(WATCH_DEBOUNCE, kick_rx.recv()) => kick,
            };
            match kick {
                Ok(Some(())) => continue,
                Ok(None) => return,
                Err(_) => break,
            }
        }
        let (Some(inner), Some(entry)) = (inner.upgrade(), entry.upgrade()) else {
            return;
        };
        if lock(&entry.orphaned_since).is_some() {
            entry.skipped_while_orphaned.store(true, Ordering::Release);
            continue;
        }
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = sync_entry(&inner, &entry) => {}
        }
    }
}

async fn gated<T>(
    gate: &tokio::sync::Mutex<()>,
    hold: Duration,
    capture: impl Future<Output = T>,
) -> T {
    let held = gate.lock().await;
    let mut capture = std::pin::pin!(capture);
    tokio::select! {
        out = &mut capture => out,
        _ = tokio::time::sleep(hold) => {
            drop(held);
            capture.await
        }
    }
}

async fn sync_entry(inner: &Arc<DiffSyncInner>, entry: &Arc<CheckoutEntry>) {
    let root = &entry.identity.root;
    let captured = gated(&inner.capture_gate, CAPTURE_GATE_HOLD, async {
        let root = root.as_path();
        let state = CheckoutState::read(&inner.repos, root).await?;
        if entry.watched_whole.load(Ordering::Acquire)
            && entry.ignored.refresh(&entry.identity, &state).await
        {
            let _ = entry.kick_tx.send(());
        }
        let key = state.key(&entry.identity).await;
        if key.is_some() && *lock(&entry.captured) == key {
            return Ok(None);
        }
        #[cfg(test)]
        entry.captures.fetch_add(1, Ordering::Relaxed);
        Ok::<_, EngineError>(Some((capture_state(root, state, None).await?, key)))
    })
    .await;
    let Some(captured) = captured.transpose() else {
        return;
    };
    if let Some(listener) = inner.sync_listener.get() {
        listener(root);
    }
    let snapshot = match captured {
        Ok((snapshot, key)) => {
            *lock(&entry.captured) = key;
            snapshot
        }
        Err(err) => {
            tracing::debug!(checkout = %root.display(), error = %err,
                "diff-sync: capture failed");
            *lock(&entry.captured) = None;
            git_status::publish(inner, entry, Vec::new(), false);
            return;
        }
    };

    if let Some((files, complete)) = &snapshot.git_status {
        git_status::publish(inner, entry, files.clone(), *complete);
    }
    if lock(&entry.checksum).as_deref() == Some(snapshot.checksum.as_str()) {
        return;
    }
    *lock(&entry.checksum) = Some(snapshot.checksum.clone());

    let diff = CheckoutDiff {
        checkout_id: entry.identity.id.clone(),
        device_id: inner.device_id.clone(),
        cwd: entry.identity.root.to_string_lossy().to_string(),
        patch: snapshot.patch.clone(),
        files: snapshot.files.clone(),
        additions: snapshot.additions,
        deletions: snapshot.deletions,
        truncated: snapshot.truncated,
        checksum: snapshot.checksum.clone(),
        updated_at: chrono::Utc::now(),
    };
    {
        let entries = lock(&inner.entries);
        if !entries.contains_key(&entry.identity.id) {
            return;
        }
    }
    publish_watch_with(inner, Some(diff));

    let chats = lock(&entry.chats).clone();
    if let Some(edge) = inner
        .edge
        .as_ref()
        .filter(|_| !crate::runner::is_cloud_platform())
    {
        for chat in &chats {
            let sidecar = DiffSidecar {
                chat_id: chat.id.clone(),
                device_id: inner.device_id.clone(),
                checkout_path: entry.identity.root.to_string_lossy().to_string(),
                branch: Some(snapshot.branch.clone()),
                head_sha: snapshot.head_sha.clone(),
                patch: snapshot.patch.clone(),
                files: snapshot.files.clone(),
                additions: snapshot.additions,
                deletions: snapshot.deletions,
                truncated: snapshot.truncated,
                published_at: chrono::Utc::now().timestamp_millis(),
            };
            let url = format!("{}/diff/{}", edge.url.trim_end_matches('/'), chat.id);
            let Ok(bearer) = edge.bearer().await else {
                tracing::debug!(chat = %chat.id, "diff-sync: sidecar skipped (token unavailable)");
                continue;
            };
            let result = inner
                .http
                .post(&url)
                .bearer_auth(&bearer)
                .json(&sidecar)
                .send()
                .await;
            match result {
                Ok(response) if !response.status().is_success() => {
                    tracing::debug!(chat = %chat.id, status = %response.status(),
                        "diff-sync: sidecar publish rejected");
                }
                Err(err) => {
                    tracing::debug!(chat = %chat.id, error = %err, "diff-sync: sidecar publish failed");
                }
                Ok(_) => {}
            }
        }
    }
}

fn publish_watch_with(inner: &Arc<DiffSyncInner>, updated: Option<CheckoutDiff>) {
    let live: HashSet<String> = lock(&inner.entries).keys().cloned().collect();
    inner.diffs_tx.send_modify(|diffs| {
        diffs.retain(|d| live.contains(&d.checkout_id));
        if let Some(updated) = updated {
            match diffs
                .iter_mut()
                .find(|d| d.checkout_id == updated.checkout_id)
            {
                Some(slot) => *slot = updated,
                None => diffs.push(updated),
            }
        }
        diffs.sort_by(|a, b| a.checkout_id.cmp(&b.checkout_id));
    });
}

fn publish_watch(inner: &Arc<DiffSyncInner>) {
    publish_watch_with(inner, None);
    let live: HashSet<String> = lock(&inner.entries).keys().cloned().collect();
    inner.statuses_tx.send_if_modified(|statuses| {
        let before = statuses.len();
        statuses.retain(|status| live.contains(&status.checkout_id));
        before != statuses.len()
    });
}

async fn diff_sync_task(
    inner: Weak<DiffSyncInner>,
    mut chats_rx: watch::Receiver<Vec<Chat>>,
    interest_changed: Arc<Notify>,
    cancel: CancellationToken,
) {
    let mut repair = zeron_sync::wake::beat_interval(REPAIR_INTERVAL);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            changed = chats_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let Some(inner) = inner.upgrade() else { break };
                let chats = chats_rx.borrow_and_update().clone();
                reconcile(&inner, chats, false).await;
            }
            _ = interest_changed.notified() => {
                let Some(inner) = inner.upgrade() else { break };
                let chats = chats_rx.borrow().clone();
                reconcile(&inner, chats, false).await;
            }
            _ = repair.tick() => {
                let Some(inner) = inner.upgrade() else { break };
                let chats = chats_rx.borrow().clone();
                reconcile(&inner, chats, true).await;
                for entry in lock(&inner.entries).values() {
                    // The user's own ignore list is watched by nobody.
                    *lock(&entry.ignored.learned_at) = None;
                    let _ = entry.kick_tx.send(());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Diff capture (exposed for tests)
// ---------------------------------------------------------------------------

pub(crate) struct Capture {
    pub stdout: Vec<u8>,
    pub truncated: bool,
}

fn capture_git<'a, S: AsRef<OsStr>>(
    cwd: &'a Path,
    args: &'a [S],
    max_bytes: usize,
) -> impl Future<Output = Result<Capture, EngineError>> + 'a {
    capture_git_in(cwd, args, max_bytes, None)
}

async fn capture_git_in<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    max_bytes: usize,
    snapshot: Option<&TreeSnapshot>,
) -> Result<Capture, EngineError> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(cwd).args(args);
    if let Some(snapshot) = snapshot {
        snapshot.apply_to(&mut cmd);
    }
    run_capped(cmd, max_bytes, false, |status| {
        format!("git exited {status}")
    })
    .await
}

pub(crate) async fn run_capped(
    mut cmd: tokio::process::Command,
    max_bytes: usize,
    exit_one_ok: bool,
    exited: impl FnOnce(std::process::ExitStatus) -> String,
) -> Result<Capture, EngineError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.as_std_mut().creation_flags(0x08000000);
    }
    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| EngineError::Other(format!("git spawn failed: {e}")))?;
    let _tree = crate::git_tree::GitTree::adopt(&child);
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| EngineError::Other("git stdout unavailable".into()))?;
    let mut out: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut truncated = false;
    loop {
        let n = stdout
            .read(&mut buf)
            .await
            .map_err(|e| EngineError::Other(format!("git read failed: {e}")))?;
        if n == 0 {
            break;
        }
        let remaining = max_bytes.saturating_sub(out.len());
        if n > remaining {
            out.extend_from_slice(&buf[..remaining]);
            truncated = true;
            let _ = child.start_kill();
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    drop(stdout);
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| EngineError::Other(format!("git wait failed: {e}")))?;
    let accepted = output.status.success() || (exit_one_ok && output.status.code() == Some(1));
    if !accepted && !truncated {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr.trim();
        return Err(EngineError::Other(if message.is_empty() {
            exited(output.status)
        } else {
            format!("git: {message}")
        }));
    }
    Ok(Capture {
        stdout: out,
        truncated,
    })
}

fn split_z(value: &[u8]) -> Vec<String> {
    value
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect()
}

fn has_non_utf8_status_path(value: &[u8]) -> bool {
    let records: Vec<&[u8]> = value
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .collect();
    let mut i = 0usize;
    while i < records.len() {
        let record = records[i];
        i += 1;
        if record.len() < 3 || record[2] != b' ' {
            continue;
        }
        if std::str::from_utf8(&record[3..]).is_err() {
            return true;
        }
        if (record.starts_with(b"R") || record.starts_with(b"C")) && i < records.len() {
            if std::str::from_utf8(records[i]).is_err() {
                return true;
            }
            i += 1;
        }
    }
    false
}

fn parse_name_status(value: &[u8]) -> Vec<DiffFileSummary> {
    let fields = split_z(value);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < fields.len() {
        let raw = fields[i].clone();
        i += 1;
        let code = raw.chars().next().unwrap_or('M');
        let Some(first) = fields.get(i).cloned() else {
            break;
        };
        i += 1;
        let renamed = code == 'R' || code == 'C';
        let second = if renamed {
            let s = fields.get(i).cloned();
            i += 1;
            s
        } else {
            None
        };
        let status = match code {
            'A' => "added",
            'D' => "deleted",
            'R' => "renamed",
            'C' => "copied",
            'U' => "unmerged",
            _ => "modified",
        };
        out.push(DiffFileSummary {
            path: second.clone().unwrap_or_else(|| first.clone()),
            old_path: second.is_some().then_some(first),
            status: status.to_string(),
            additions: 0,
            deletions: 0,
            binary: false,
        });
    }
    out
}

pub(crate) fn numstat_records(value: &[u8]) -> impl Iterator<Item = (&str, &str, &[u8])> {
    // With -z, a rename record is `adds<TAB>dels<TAB><NUL>old<NUL>new<NUL>`.
    let mut records = value.split(|b| *b == 0);
    std::iter::from_fn(move || {
        loop {
            let record = records.next()?;
            if record.is_empty() {
                continue;
            }
            let mut parts = record.splitn(3, |b| *b == b'\t');
            let mut count = || std::str::from_utf8(parts.next().unwrap_or_default()).unwrap_or("");
            let (adds, dels) = (count(), count());
            let inline_path = parts.next().unwrap_or_default();
            let path = if inline_path.is_empty() {
                records.next();
                records.next().unwrap_or_default()
            } else {
                inline_path
            };
            return Some((adds, dels, path));
        }
    })
}

fn apply_numstat(files: &mut [DiffFileSummary], value: &[u8]) {
    for (adds, dels, path) in numstat_records(value) {
        let path = String::from_utf8_lossy(path);
        if let Some(file) = files.iter_mut().find(|f| f.path == path) {
            file.additions = adds.parse().unwrap_or(0);
            file.deletions = dels.parse().unwrap_or(0);
            file.binary = adds == "-" || dels == "-";
        }
    }
}

fn quote_patch_path(path: &str) -> String {
    if path
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\\')
    {
        serde_json::to_string(path).unwrap_or_else(|_| format!("\"{path}\""))
    } else {
        path.to_string()
    }
}

fn untracked_patch(path: &str, content: &str) -> String {
    let mut lines: Vec<&str> = content.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let body: String = lines
        .iter()
        .map(|line| format!("+{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let a = quote_patch_path(&format!("a/{path}"));
    let b = quote_patch_path(&format!("b/{path}"));
    format!(
        "diff --git {a} {b}\nnew file mode 100644\n--- /dev/null\n+++ {b}\n@@ -0,0 +1,{} @@\n{body}\n",
        lines.len()
    )
}

fn validate_diff_path(path: &str) -> Result<&Path, EngineError> {
    let path = Path::new(path);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(EngineError::Other("diff path escapes checkout".into()));
    }
    Ok(path)
}

fn decode_diff_source(
    bytes: Vec<u8>,
) -> Result<(Option<String>, Option<String>, bool), EngineError> {
    if bytes.contains(&0) {
        return Ok((None, None, true));
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => return Ok((None, None, true)),
    };
    let hash = crate::repos::hex(&Sha256::digest(text.as_bytes()));
    Ok((Some(text), Some(hash), false))
}

async fn read_worktree_source(root: &Path, path: &Path) -> Result<Capture, EngineError> {
    let canonical_root = tokio::fs::canonicalize(root)
        .await
        .map_err(|error| EngineError::Other(format!("canonical checkout: {error}")))?;
    let full = root.join(path);
    let metadata = tokio::fs::symlink_metadata(&full)
        .await
        .map_err(|error| EngineError::Other(format!("read diff file metadata: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(EngineError::Other(
            "diff source is not a regular checkout file".into(),
        ));
    }
    let canonical = tokio::fs::canonicalize(&full)
        .await
        .map_err(|error| EngineError::Other(format!("canonical diff file: {error}")))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(EngineError::Other("diff source escapes checkout".into()));
    }
    if metadata.len() > MAX_DIFF_SOURCE_BYTES as u64 {
        return Ok(Capture {
            stdout: Vec::new(),
            truncated: true,
        });
    }
    let stdout = tokio::fs::read(&canonical)
        .await
        .map_err(|error| EngineError::Other(format!("read diff file: {error}")))?;
    Ok(Capture {
        stdout,
        truncated: false,
    })
}

async fn read_git_source(
    root: &Path,
    revision: &str,
    snapshot: Option<&TreeSnapshot>,
    path: &Path,
) -> Result<Capture, EngineError> {
    let spec = format!("{revision}:{}", path.to_string_lossy());
    capture_git_in(
        root,
        &["cat-file", "blob", &spec],
        MAX_DIFF_SOURCE_BYTES,
        snapshot,
    )
    .await
}

pub async fn read_diff_file_text(
    root: &Path,
    base: &str,
    file: &DiffFileSummary,
) -> Result<DiffFileTextPair, EngineError> {
    read_diff_file_text_at(root, base, None, None, file).await
}

pub(crate) async fn read_diff_file_text_at(
    root: &Path,
    base: &str,
    base_snapshot: Option<&TreeSnapshot>,
    target: Option<&str>,
    file: &DiffFileSummary,
) -> Result<DiffFileTextPair, EngineError> {
    let new_path = validate_diff_path(&file.path)?;
    let old_path = validate_diff_path(file.old_path.as_deref().unwrap_or(&file.path))?;

    let old = if file.status == "added" {
        None
    } else {
        Some(read_git_source(root, base, base_snapshot, old_path).await?)
    };
    let new = if file.status == "deleted" {
        None
    } else if let Some(target) = target {
        Some(read_git_source(root, target, None, new_path).await?)
    } else {
        Some(read_worktree_source(root, new_path).await?)
    };
    let truncated = old.as_ref().is_some_and(|source| source.truncated)
        || new.as_ref().is_some_and(|source| source.truncated);
    if truncated {
        return Ok(DiffFileTextPair {
            old_text: None,
            new_text: None,
            old_content_hash: None,
            new_content_hash: None,
            binary: false,
            truncated: true,
        });
    }
    let (old_text, old_content_hash, old_binary) = match old {
        Some(source) => decode_diff_source(source.stdout)?,
        None => (None, None, false),
    };
    let (new_text, new_content_hash, new_binary) = match new {
        Some(source) => decode_diff_source(source.stdout)?,
        None => (None, None, false),
    };
    let binary = old_binary || new_binary || file.binary;
    Ok(DiffFileTextPair {
        old_text: (!binary).then_some(old_text).flatten(),
        new_text: (!binary).then_some(new_text).flatten(),
        old_content_hash: (!binary).then_some(old_content_hash).flatten(),
        new_content_hash: (!binary).then_some(new_content_hash).flatten(),
        binary,
        truncated: false,
    })
}

pub(crate) async fn commit_diff_base(root: &Path, sha: &str) -> String {
    let parent_spec = format!("{sha}^");
    let parent = capture_git(root, &["rev-parse", "--verify", &parent_spec], 256)
        .await
        .map(|capture| String::from_utf8_lossy(&capture.stdout).trim().to_string())
        .unwrap_or_default();
    if parent.is_empty() {
        EMPTY_TREE_SHA.to_string()
    } else {
        parent
    }
}

pub async fn working_diff_base(root: &Path) -> Result<String, EngineError> {
    let head = capture_git(root, &["rev-parse", "--verify", "HEAD"], 256)
        .await
        .map(|capture| String::from_utf8_lossy(&capture.stdout).trim().to_string())
        .unwrap_or_default();
    Ok(if head.is_empty() {
        EMPTY_TREE_SHA.into()
    } else {
        head
    })
}

pub async fn capture_diff(repos: &Repos, root: &Path) -> Result<DiffSnapshot, EngineError> {
    capture_diff_against(repos, root, None).await
}

pub async fn capture_diff_against(
    repos: &Repos,
    root: &Path,
    base_override: Option<&str>,
) -> Result<DiffSnapshot, EngineError> {
    let state = CheckoutState::read(repos, root).await?;
    capture_state(root, state, base_override).await
}

struct CheckoutState {
    head: String,
    branch: String,
    status: Capture,
}

impl CheckoutState {
    async fn read(repos: &Repos, root: &Path) -> Result<Self, EngineError> {
        let head = capture_git(root, &["rev-parse", "--verify", "HEAD"], 256)
            .await
            .map(|c| String::from_utf8_lossy(&c.stdout).trim().to_string())
            .unwrap_or_default();
        let branch = repos
            .current_branch(root)
            .await
            .unwrap_or_else(|_| "HEAD".into());
        let status = capture_git(
            root,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
            ],
            2 * 1024 * 1024,
        )
        .await?;
        Ok(Self {
            head,
            branch,
            status,
        })
    }

    fn paths(&self) -> impl Iterator<Item = PathBuf> + use<> {
        let (tracked, untracked) = status_paths(&self.status.stdout);
        tracked
            .into_iter()
            .chain(untracked)
            .map(|path| PathBuf::from(path_argument(&path)))
    }

    /// What the working diff is made from, or `None` where a change could
    /// leave no trace in it. Two reads with one key have one diff.
    async fn key(&self, identity: &CheckoutIdentity) -> Option<String> {
        if self.status.truncated || has_non_utf8_status_path(&self.status.stdout) {
            return None;
        }
        let mut hasher = Sha256::new();
        for part in [
            self.head.as_bytes(),
            self.branch.as_bytes(),
            &self.status.stdout,
        ] {
            hasher.update(part);
            hasher.update([0u8]);
        }
        let paths: Vec<PathBuf> = self.paths().map(|path| identity.root.join(path)).collect();
        let git_dir = identity.git_dir.clone();
        tokio::task::spawn_blocking(move || {
            let settings = git_config_files(&git_dir).into_iter().chain([
                common_dir(&git_dir).join("info/attributes"),
                user_git_dir().join("attributes"),
            ]);
            // Settings are often links into a folder of dotfiles.
            let settings = settings.map(|path| std::fs::canonicalize(&path).unwrap_or(path));
            for path in paths.into_iter().chain(settings) {
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) => {
                        hash_file_state(&mut hasher, &meta)?;
                        #[cfg(windows)]
                        hasher.update(change_time(&path)?.to_le_bytes());
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        hasher.update([0u8]);
                    }
                    Err(_) => return None,
                }
            }
            Some(crate::repos::hex(&hasher.finalize()))
        })
        .await
        .ok()?
    }
}

fn hash_file_state(hasher: &mut Sha256, meta: &std::fs::Metadata) -> Option<()> {
    let written = meta.modified().ok()?;
    let modified = written.duration_since(std::time::UNIX_EPOCH).ok()?;
    // A second write right after this one can carry the same time, on FAT for two seconds.
    let one_time = if modified.subsec_nanos() == 0 {
        Duration::from_secs(2)
    } else {
        WATCH_DEBOUNCE
    };
    if meta.is_dir() || written.elapsed().ok()? < one_time {
        return None;
    }
    hasher.update(modified.as_nanos().to_le_bytes());
    hasher.update(meta.len().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        for part in [meta.ctime(), meta.ctime_nsec(), meta.ino() as i64] {
            hasher.update(part.to_le_bytes());
        }
    }
    Some(())
}

/// Moves with every change, also when a tool puts the file's own time back.
#[cfg(windows)]
fn change_time(path: &Path) -> Option<i64> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FileBasicInfo, GetFileInformationByHandleEx,
    };
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw mut info).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    (read != 0).then_some(info.ChangeTime)
}

async fn capture_state(
    root: &Path,
    state: CheckoutState,
    base_override: Option<&str>,
) -> Result<DiffSnapshot, EngineError> {
    let CheckoutState {
        head,
        branch,
        status,
    } = state;
    let base: &str = match base_override {
        Some(base) => base,
        None if head.is_empty() => EMPTY_TREE_SHA,
        None => &head,
    };

    let names = capture_git(
        root,
        &["diff", "--name-status", "-z", "--find-renames", base, "--"],
        2 * 1024 * 1024,
    )
    .await?;
    let nums = capture_git(
        root,
        &["diff", "--numstat", "-z", "--find-renames", base, "--"],
        2 * 1024 * 1024,
    )
    .await?;
    let tracked = capture_git(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-color",
            "--find-renames",
            "--unified=3",
            base,
            "--",
        ],
        MAX_PATCH_BYTES,
    )
    .await?;

    let mut files = parse_name_status(&names.stdout);
    apply_numstat(&mut files, &nums.stdout);
    let mut patch = String::from_utf8_lossy(&tracked.stdout).to_string();
    let mut truncated = tracked.truncated || names.truncated || nums.truncated || status.truncated;
    if has_non_utf8_status_path(&status.stdout) {
        truncated = true;
    }

    if tracked.truncated {
        let boundary = patch.rfind('\n').unwrap_or(0);
        patch.truncate(boundary);
        patch.push_str("\n# Zeron diff truncated\n");
    }

    let mut untracked: Vec<String> = Vec::new();
    let records = split_z(&status.stdout);
    let mut i = 0usize;
    while i < records.len() {
        let record = &records[i];
        i += 1;
        if record.len() < 3 {
            continue;
        }
        let (code, path) = record.split_at(2);
        if code.starts_with('R') || code.starts_with('C') {
            i += 1;
        }
        if code == "??" {
            untracked.push(path.trim_start().to_string());
        }
    }
    untracked.sort();

    let mut untracked_budget = MAX_PATCH_BYTES;
    for path in untracked {
        if untracked_budget == 0 {
            truncated = true;
            break;
        }
        let full = root.join(&path);
        let binary;
        let mut additions = 0u32;
        let Ok(metadata) = tokio::fs::symlink_metadata(&full).await else {
            continue;
        };
        let size = metadata.len();
        if metadata.is_dir() {
            binary = true;
        } else if size > MAX_PATCH_BYTES as u64 {
            binary = true;
            truncated = true;
        } else {
            let content = if metadata.file_type().is_symlink() {
                tokio::fs::read_link(&full)
                    .await
                    .map(|path| path.to_string_lossy().into_owned().into_bytes())
            } else {
                async {
                    let file = tokio::fs::File::open(&full).await?;
                    let mut bytes = Vec::new();
                    file.take(untracked_budget as u64 + 1)
                        .read_to_end(&mut bytes)
                        .await?;
                    Ok::<_, std::io::Error>(bytes)
                }
                .await
            };
            match content {
                Ok(bytes) => {
                    if bytes.len() > untracked_budget {
                        truncated = true;
                        break;
                    }
                    untracked_budget = untracked_budget.saturating_sub(bytes.len().max(1));
                    binary = bytes.contains(&0);
                    if !binary {
                        let text = String::from_utf8_lossy(&bytes).to_string();
                        additions = if text.is_empty() {
                            0
                        } else {
                            (text.split('\n').count() - usize::from(text.ends_with('\n'))) as u32
                        };
                        let addition = untracked_patch(&path, &text);
                        if patch.len() + addition.len() <= MAX_PATCH_BYTES {
                            if !patch.is_empty() && !patch.ends_with('\n') {
                                patch.push('\n');
                            }
                            patch.push_str(&addition);
                        } else {
                            truncated = true;
                        }
                    }
                }
                Err(_) => continue,
            }
        }
        files.push(DiffFileSummary {
            path,
            old_path: None,
            status: "added".to_string(),
            additions,
            deletions: 0,
            binary,
        });
    }

    let additions: u32 = files.iter().map(|f| f.additions).sum();
    let deletions: u32 = files.iter().map(|f| f.deletions).sum();
    let files_json = serde_json::to_string(&files)
        .map_err(|e| EngineError::Other(format!("diff files serialize: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(branch.as_bytes());
    hasher.update([0u8]);
    hasher.update(head.as_bytes());
    hasher.update([0u8]);
    hasher.update(patch.as_bytes());
    hasher.update([0u8]);
    hasher.update(files_json.as_bytes());
    hasher.update(if truncated { b"1" } else { b"0" });
    let checksum = crate::repos::hex(&hasher.finalize());

    Ok(DiffSnapshot {
        git_status: Some(git_status::parse(&status.stdout, status.truncated)),
        branch,
        head_sha: (!head.is_empty()).then_some(head),
        patch,
        files,
        additions,
        deletions,
        truncated,
        checksum,
    })
}

fn status_paths(status: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let records: Vec<&[u8]> = status
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .collect();
    let mut tracked = Vec::new();
    let mut untracked = Vec::new();
    let mut i = 0usize;
    while i < records.len() {
        let record = records[i];
        i += 1;
        if record.len() < 4 || record[2] != b' ' {
            continue;
        }
        let code = &record[..2];
        let path = record[3..].to_vec();
        if code == b"??" {
            untracked.push(path);
            continue;
        }
        if code == b"!!" {
            continue;
        }
        tracked.push(path);
        if (code.contains(&b'R') || code.contains(&b'C')) && i < records.len() {
            tracked.push(records[i].to_vec());
            i += 1;
        }
    }
    tracked.sort();
    tracked.dedup();
    untracked.sort();
    untracked.dedup();
    (tracked, untracked)
}

#[cfg(unix)]
pub(crate) fn path_argument(path: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt as _;
    OsString::from_vec(path.to_vec())
}

#[cfg(not(unix))]
pub(crate) fn path_argument(path: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(path).into_owned())
}

const MAX_PATH_ARGUMENT_BYTES: usize = 16 * 1024;

fn path_batches(paths: &[Vec<u8>], budget: usize) -> Vec<&[Vec<u8>]> {
    let mut batches = Vec::new();
    let mut start = 0usize;
    let mut bytes = 0usize;
    for (index, path) in paths.iter().enumerate() {
        let cost = path.len() + 1;
        if index > start && bytes + cost > budget {
            batches.push(&paths[start..index]);
            start = index;
            bytes = 0;
        }
        bytes += cost;
    }
    if start < paths.len() {
        batches.push(&paths[start..]);
    }
    batches
}

async fn run_git_for_paths(
    root: &Path,
    fixed_args: &[OsString],
    paths: &[Vec<u8>],
) -> Result<(), EngineError> {
    for batch in path_batches(paths, MAX_PATH_ARGUMENT_BYTES) {
        run_git_for_path_batch(root, fixed_args, batch).await?;
    }
    Ok(())
}

async fn run_git_for_path_batch(
    root: &Path,
    fixed_args: &[OsString],
    paths: &[Vec<u8>],
) -> Result<(), EngineError> {
    let mut command = tokio::process::Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.as_std_mut().creation_flags(0x08000000);
    }
    command
        .arg("-C")
        .arg(root)
        .arg("--literal-pathspecs")
        .args(fixed_args)
        .arg("--");
    for path in paths {
        command.arg(path_argument(path));
    }
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    command.kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|error| EngineError::Other(format!("git spawn failed: {error}")))?;
    let _tree = crate::git_tree::GitTree::adopt(&child);
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| EngineError::Other(format!("git spawn failed: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.trim();
    Err(EngineError::Other(if message.is_empty() {
        format!("git discard failed ({})", output.status)
    } else {
        format!("git: {message}")
    }))
}

pub(crate) fn remove_empty_ancestors(root: &Path, file: &Path) {
    let mut parent = file.parent();
    while let Some(directory) = parent {
        if directory == root || std::fs::remove_dir(directory).is_err() {
            break;
        }
        parent = directory.parent();
    }
}

/// Restore staged and unstaged tracked paths to the snapshot's HEAD, then ask
/// Git to remove only the exact untracked paths it reported. Ignored files are
/// excluded by porcelain status and `git clean` intentionally omits `-x`;
/// nested repositories and submodule contents are never recursively cleaned.
pub async fn discard_working_tree(
    repos: &Repos,
    root: &Path,
    expected_checksum: &str,
) -> Result<DiffSnapshot, EngineError> {
    let snapshot = capture_diff(repos, root).await?;
    let head = snapshot.head_sha.as_deref().ok_or_else(|| {
        EngineError::Other("cannot discard changes before the first commit".into())
    })?;
    if snapshot.truncated {
        return Err(EngineError::Other(
            "cannot safely discard a partial diff snapshot".into(),
        ));
    }
    if snapshot.checksum != expected_checksum {
        return Err(EngineError::Other(
            "working tree changed since the confirmation was opened".into(),
        ));
    }

    let status = capture_git(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
        ],
        2 * 1024 * 1024,
    )
    .await?;
    if status.truncated {
        return Err(EngineError::Other(
            "cannot safely discard a truncated working-tree status".into(),
        ));
    }
    let (tracked, untracked) = status_paths(&status.stdout);
    let is_directory = |path: &Vec<u8>| {
        std::fs::symlink_metadata(root.join(PathBuf::from(path_argument(path))))
            .is_ok_and(|metadata| metadata.is_dir())
    };
    if untracked.iter().any(is_directory) {
        return Err(EngineError::Other(
            "cannot discard an untracked nested repository safely".into(),
        ));
    }
    if tracked.iter().any(is_directory) {
        return Err(EngineError::Other(
            "cannot discard submodule or directory changes safely".into(),
        ));
    }

    let restore_args = [
        OsString::from("restore"),
        OsString::from(format!("--source={head}")),
        OsString::from("--staged"),
        OsString::from("--worktree"),
    ];
    run_git_for_paths(root, &restore_args, &tracked).await?;
    let clean_args = [OsString::from("clean"), OsString::from("-fd")];
    run_git_for_paths(root, &clean_args, &untracked).await?;
    for path in &untracked {
        remove_empty_ancestors(root, &root.join(PathBuf::from(path_argument(path))));
    }

    let final_snapshot = capture_diff(repos, root).await?;
    if !final_snapshot.files.is_empty() || !final_snapshot.patch.trim().is_empty() {
        return Err(EngineError::Other(
            "some changes could not be discarded safely".into(),
        ));
    }
    Ok(final_snapshot)
}

pub async fn capture_commit_diff(
    repos: &Repos,
    root: &Path,
    sha: &str,
) -> Result<DiffSnapshot, EngineError> {
    let base = commit_diff_base(root, sha).await;
    let branch = repos
        .current_branch(root)
        .await
        .unwrap_or_else(|_| "HEAD".into());
    let names = capture_git(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            &base,
            sha,
            "--",
        ],
        2 * 1024 * 1024,
    )
    .await?;
    let nums = capture_git(
        root,
        &[
            "diff",
            "--numstat",
            "-z",
            "--find-renames",
            &base,
            sha,
            "--",
        ],
        2 * 1024 * 1024,
    )
    .await?;
    let tracked = capture_git(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-color",
            "--find-renames",
            "--unified=3",
            &base,
            sha,
            "--",
        ],
        MAX_PATCH_BYTES,
    )
    .await?;
    let mut files = parse_name_status(&names.stdout);
    apply_numstat(&mut files, &nums.stdout);
    let mut patch = String::from_utf8_lossy(&tracked.stdout).to_string();
    let truncated = tracked.truncated || names.truncated || nums.truncated;
    if tracked.truncated {
        let boundary = patch.rfind('\n').unwrap_or(0);
        patch.truncate(boundary);
        patch.push_str("\n# Comet diff truncated\n");
    }
    let additions: u32 = files.iter().map(|f| f.additions).sum();
    let deletions: u32 = files.iter().map(|f| f.deletions).sum();
    let files_json = serde_json::to_string(&files)
        .map_err(|e| EngineError::Other(format!("diff files serialize: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(branch.as_bytes());
    hasher.update([0u8]);
    hasher.update(sha.as_bytes());
    hasher.update([0u8]);
    hasher.update(patch.as_bytes());
    hasher.update([0u8]);
    hasher.update(files_json.as_bytes());
    hasher.update(if truncated { b"1" } else { b"0" });
    let checksum = crate::repos::hex(&hasher.finalize());
    Ok(DiffSnapshot {
        branch,
        head_sha: Some(sha.to_string()),
        git_status: None,
        patch,
        files,
        additions,
        deletions,
        truncated,
        checksum,
    })
}

pub async fn merge_base(root: &Path, base_ref: &str) -> Result<String, EngineError> {
    let capture = capture_git(root, &["merge-base", base_ref, "HEAD"], 256).await?;
    let sha = String::from_utf8_lossy(&capture.stdout).trim().to_string();
    if sha.is_empty() {
        return Err(EngineError::Other(format!("no merge base with {base_ref}")));
    }
    Ok(sha)
}

pub async fn capture_turn_diff(
    repos: &Repos,
    root: &Path,
    turn: &TreeSnapshot,
) -> Result<DiffSnapshot, EngineError> {
    let current = turn_snapshot::snapshot_tree_onto(repos, root, Some(turn)).await?;
    let turn_tree = turn.tree();
    let current_tree = current.tree();
    let head = capture_git(root, &["rev-parse", "--verify", "HEAD"], 256)
        .await
        .map(|c| String::from_utf8_lossy(&c.stdout).trim().to_string())
        .unwrap_or_default();
    let branch = repos
        .current_branch(root)
        .await
        .unwrap_or_else(|_| "HEAD".into());

    let names = capture_git_in(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            turn_tree,
            current_tree,
            "--",
        ],
        2 * 1024 * 1024,
        Some(&current),
    )
    .await?;
    let nums = capture_git_in(
        root,
        &[
            "diff",
            "--numstat",
            "-z",
            "--find-renames",
            turn_tree,
            current_tree,
            "--",
        ],
        2 * 1024 * 1024,
        Some(&current),
    )
    .await?;
    let tracked = capture_git_in(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-color",
            "--find-renames",
            "--unified=3",
            turn_tree,
            current_tree,
            "--",
        ],
        MAX_PATCH_BYTES,
        Some(&current),
    )
    .await?;

    let mut files = parse_name_status(&names.stdout);
    apply_numstat(&mut files, &nums.stdout);
    let mut patch = String::from_utf8_lossy(&tracked.stdout).to_string();
    let truncated = tracked.truncated || names.truncated || nums.truncated;
    if tracked.truncated {
        let boundary = patch.rfind('\n').unwrap_or(0);
        patch.truncate(boundary);
        patch.push_str("\n# Zeron diff truncated\n");
    }

    let additions: u32 = files.iter().map(|f| f.additions).sum();
    let deletions: u32 = files.iter().map(|f| f.deletions).sum();
    let files_json = serde_json::to_string(&files)
        .map_err(|e| EngineError::Other(format!("diff files serialize: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(branch.as_bytes());
    hasher.update([0u8]);
    hasher.update(head.as_bytes());
    hasher.update([0u8]);
    hasher.update(patch.as_bytes());
    hasher.update([0u8]);
    hasher.update(files_json.as_bytes());
    hasher.update(if truncated { b"1" } else { b"0" });
    let checksum = crate::repos::hex(&hasher.finalize());

    Ok(DiffSnapshot {
        branch,
        head_sha: (!head.is_empty()).then_some(head),
        git_status: None,
        patch,
        files,
        additions,
        deletions,
        truncated,
        checksum,
    })
}

#[cfg(test)]
mod watch_budget_tests {
    use super::{
        CheckoutIdentity, MAX_WATCH_DIRS, exceeds_watch_budget, has_non_utf8_status_path,
        is_checkout_change, path_batches, watch_targets,
    };

    #[tokio::test]
    async fn the_capture_gate_takes_turns_and_lets_go_of_a_stuck_capture() {
        use std::sync::Arc;
        use std::time::Duration;
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let first = tokio::spawn({
            let gate = gate.clone();
            async move {
                super::gated(&gate, Duration::from_secs(600), async {
                    released.await.unwrap();
                })
                .await;
            }
        });
        tokio::task::yield_now().await;
        tokio::time::timeout(
            Duration::from_millis(200),
            super::gated(&gate, Duration::from_secs(600), async {}),
        )
        .await
        .expect_err("the gate is taken");
        release.send(()).unwrap();
        first.await.unwrap();
        super::gated(&gate, Duration::from_secs(600), async {}).await;

        let stuck = tokio::spawn({
            let gate = gate.clone();
            async move {
                super::gated(&gate, Duration::from_millis(50), std::future::pending::<()>()).await;
            }
        });
        tokio::time::timeout(
            Duration::from_secs(5),
            super::gated(&gate, Duration::from_secs(600), async {}),
        )
        .await
        .expect("the next capture runs beside the stuck one");
        stuck.abort();
    }

    #[tokio::test]
    async fn watcher_stays_quiet_on_reads_and_kicks_on_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let hub = crate::fs_watch::FsWatchHub::new();
        let (watchers, whole) = super::build_watchers(
            &hub,
            &identity(&root, &root.join(".git")),
            &Default::default(),
            &tx,
        );
        assert!(whole);
        hub.apply();
        assert!(watchers.iter().all(super::FsWatch::is_live));
        rx.try_recv().expect("going live kicks a sync");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        while rx.try_recv().is_ok() {}

        let _ = std::fs::read(root.join("a.txt")).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(rx.try_recv().is_err(), "a read must not kick a sync");

        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("a write kicks a sync")
            .expect("kick channel open");
    }

    fn git(root: &std::path::Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=test", "-c", "user.email=test@test"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    #[tokio::test]
    async fn a_build_in_an_ignored_folder_kicks_no_sync() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap().join("repo");
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join("objects")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n*.o\n").unwrap();
        std::fs::write(root.join("target/debug/out"), "one\n").unwrap();
        std::fs::write(root.join("objects/a.o"), "one\n").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "initial"]);

        let repos = crate::Repos::new(tmp.path(), "device-1");
        let ignored = std::sync::Arc::new(super::IgnoredFolders::default());
        let checkout = identity(&root, &root.join(".git"));
        let refresh = async || {
            let state = super::CheckoutState::read(&repos, &root).await.unwrap();
            ignored.refresh(&checkout, &state).await
        };
        assert!(!refresh().await);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let hub = crate::fs_watch::FsWatchHub::new();
        let (_watchers, _) = super::build_watchers(&hub, &checkout, &ignored, &tx);
        hub.apply();
        let mut kicked = async |write: &dyn Fn()| {
            tokio::time::sleep(Duration::from_millis(500)).await;
            while rx.try_recv().is_ok() {}
            write();
            tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .is_ok()
        };
        let build = || std::fs::write(root.join("target/debug/out"), "two\n").unwrap();

        assert!(!kicked(&build).await, "Git ignores the whole folder");
        assert!(
            kicked(&|| std::fs::write(root.join("objects/new.c"), "").unwrap()).await,
            "only the files in this folder were ignored"
        );

        git(&root, &["add", "-f", "target/debug/out"]);
        assert!(refresh().await, "a file of the folder is tracked now");
        assert!(kicked(&build).await);
    }

    #[tokio::test]
    async fn a_commit_kicks_when_the_git_folder_lies_in_an_ignored_one() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap().join("repo");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join(".gitignore"), "gitdata/\n").unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        git(
            &root,
            &["init", "-q", "-b", "main", "--separate-git-dir=gitdata"],
        );
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "initial"]);
        std::fs::write(root.join("a.txt"), "two\n").unwrap();

        let repos = crate::Repos::new(tmp.path(), "device-1");
        let checkout = identity(&root, &root.join("gitdata"));
        let ignored = std::sync::Arc::new(super::IgnoredFolders::default());
        let state = super::CheckoutState::read(&repos, &root).await.unwrap();
        ignored.refresh(&checkout, &state).await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let hub = crate::fs_watch::FsWatchHub::new();
        let (_watchers, _) = super::build_watchers(&hub, &checkout, &ignored, &tx);
        hub.apply();
        tokio::time::sleep(Duration::from_millis(500)).await;
        while rx.try_recv().is_ok() {}
        git(&root, &["commit", "-q", "-am", "second"]);
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("the commit emptied the diff")
            .expect("kick channel open");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unchanged_checkout_is_not_diffed_again() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "initial"]);
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        let core = crate::EngineCore::assemble(
            &tmp.path().join("engine"),
            std::sync::Arc::new(crate::HarnessRegistry::new()),
            zeron_proto::HarnessId::Mock,
            None,
        )
        .unwrap();
        let path = root.to_string_lossy();
        core.workspace
            .create_space("space-1", &core.device_id, &path, None, true)
            .unwrap();
        core.workspace
            .create_chat("chat-1", Some("space-1"), None, None, None)
            .unwrap();
        let sync = &core.diff_sync;
        let _interest = sync.retain_chat("chat-1");
        let shows = async |line: &str| {
            tokio::time::timeout(Duration::from_secs(60), async {
                loop {
                    sync.reconcile_now().await;
                    if sync
                        .watch_diffs()
                        .borrow()
                        .iter()
                        .any(|d| d.patch.contains(line))
                    {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .expect(line)
        };
        shows("+two").await;
        let entry = super::lock(&sync.inner.entries)
            .values()
            .next()
            .cloned()
            .unwrap();
        // A file written a moment ago is always read again.
        tokio::time::sleep(super::WATCH_DEBOUNCE).await;
        super::sync_entry(&sync.inner, &entry).await;

        let captured = entry.captures.load(Ordering::Relaxed);
        for _ in 0..5 {
            super::sync_entry(&sync.inner, &entry).await;
        }
        assert_eq!(entry.captures.load(Ordering::Relaxed), captured);

        std::fs::write(root.join("a.txt"), "six\n").unwrap();
        shows("+six").await;
        core.shutdown().await;
    }

    #[test]
    fn reads_do_not_kick_a_sync_but_writes_do() {
        use notify::event::{
            AccessKind, AccessMode, CreateKind, DataChange, EventKind, ModifyKind, RemoveKind,
        };
        for kind in [
            EventKind::Access(AccessKind::Open(AccessMode::Any)),
            EventKind::Access(AccessKind::Close(AccessMode::Read)),
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
        ] {
            assert!(!is_checkout_change(&notify::Event::new(kind)), "{kind:?}");
        }
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            EventKind::Remove(RemoveKind::File),
            EventKind::Any,
        ] {
            assert!(is_checkout_change(&notify::Event::new(kind)), "{kind:?}");
        }
    }

    #[test]
    fn path_batches_split_on_budget_and_keep_every_path() {
        let paths: Vec<Vec<u8>> = ["aaa", "bbb", "cc", "dddddddddd", "e"]
            .iter()
            .map(|path| path.as_bytes().to_vec())
            .collect();
        let batches = path_batches(&paths, 8);
        let sizes: Vec<usize> = batches.iter().map(|batch| batch.len()).collect();
        assert_eq!(sizes, vec![2, 1, 1, 1]);
        assert_eq!(batches.concat(), paths);
        assert!(path_batches(&[], 8).is_empty());
    }

    #[test]
    fn non_utf8_status_paths_are_marked_unsafe_for_destructive_actions() {
        assert!(has_non_utf8_status_path(b"?? invalid-\xff.txt\0"));
        assert!(!has_non_utf8_status_path(b"?? valid.txt\0"));
    }

    #[test]
    fn small_tree_is_watchable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src/a/b")).unwrap();
        std::fs::create_dir_all(root.join("src/c")).unwrap();
        std::fs::write(root.join("src/a/f.txt"), "x").unwrap();
        assert!(!exceeds_watch_budget(root));
    }

    #[test]
    fn budget_is_exceeded_and_probe_stays_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for i in 0..(MAX_WATCH_DIRS + 50) {
            std::fs::create_dir(root.join(format!("d{i}"))).unwrap();
        }
        assert!(exceeds_watch_budget(root));
    }

    fn identity(root: &std::path::Path, git_dir: &std::path::Path) -> CheckoutIdentity {
        CheckoutIdentity {
            id: "test".into(),
            root: root.to_path_buf(),
            git_dir: git_dir.to_path_buf(),
        }
    }

    #[test]
    fn small_checkout_watches_root_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join(".git/refs")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        assert_eq!(
            watch_targets(&identity(root, &root.join(".git"))),
            vec![root.to_path_buf()]
        );
    }

    #[test]
    fn linked_worktree_watches_root_and_git_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("wt");
        let git_dir = tmp.path().join("main/.git/worktrees/wt");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(&git_dir).unwrap();
        assert_eq!(
            watch_targets(&identity(&root, &git_dir)),
            vec![root.clone(), git_dir]
        );
    }

    #[test]
    fn over_budget_root_falls_back_to_the_git_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join(".git/refs")).unwrap();
        for i in 0..(MAX_WATCH_DIRS + 50) {
            std::fs::create_dir(root.join(format!("d{i}"))).unwrap();
        }
        assert_eq!(
            watch_targets(&identity(root, &root.join(".git"))),
            vec![root.join(".git")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_dir_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("real/inner")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("real/inner/loop")).unwrap();
        assert!(!exceeds_watch_budget(root));
    }
}
