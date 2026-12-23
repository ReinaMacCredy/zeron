use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use zeron_proto::{Chat, ChatWorkTree, ToolCall, WorkTreeState};

use crate::EngineError;
use crate::diff_sync::CheckoutDiffSync;
use crate::fs_watch::{FsWatch, FsWatchHub};
use crate::repos::Repos;
use crate::workspace_host::WorkspaceHost;

const BASE_WATCH_DEBOUNCE: Duration = Duration::from_millis(300);
const LOOK_APART: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
}

pub(crate) fn parse_worktree_list(listing: &str) -> Vec<Worktree> {
    let mut entries: Vec<Worktree> = Vec::new();
    for line in listing.lines().map(str::trim) {
        if let Some(path) = line.strip_prefix("worktree ") {
            entries.push(Worktree {
                path: canonical(Path::new(path)),
                head: None,
                branch: None,
            });
        } else if let Some(entry) = entries.last_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                entry.head = Some(head.to_owned());
            } else if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.to_owned());
            }
        }
    }
    entries
}

pub(crate) fn worktree_holding<'a>(path: &Path, listing: &'a [Worktree]) -> Option<&'a Worktree> {
    listing
        .iter()
        .skip(1)
        .filter(|worktree| path.starts_with(&worktree.path))
        .max_by_key(|worktree| worktree.path.components().count())
}

pub(crate) fn worktree_made_by<'a>(
    command: &str,
    before: &[Worktree],
    after: &'a [Worktree],
) -> Option<&'a Worktree> {
    after.iter().skip(1).find(|worktree| {
        !before.iter().any(|old| old.path == worktree.path)
            && worktree
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.is_empty() && command.contains(name))
    })
}

fn in_unlisted_worktree(path: &Path, listing: &[Worktree]) -> bool {
    worktree_holding(path, listing).is_none()
        && path.ancestors().any(|dir| dir.join(".git").is_file())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BranchFacts {
    pub ahead: u32,
    pub made_commits: Option<bool>,
}

impl BranchFacts {
    const NONE: Self = Self {
        ahead: 0,
        made_commits: Some(false),
    };
}

fn base_of(listing: &[Worktree]) -> Option<&String> {
    let main = listing.first()?;
    main.branch.as_ref().or(main.head.as_ref())
}

fn describe(
    listing: &[Worktree],
    worktree: &Worktree,
    facts: BranchFacts,
    dirty_files: u32,
    previous: Option<&ChatWorkTree>,
) -> ChatWorkTree {
    let previous =
        previous.filter(|previous| canonical(Path::new(&previous.path)) == worktree.path);
    ChatWorkTree {
        state: classify(
            worktree.branch.as_deref(),
            base_of(listing).map(String::as_str),
            facts,
            previous.map(|previous| previous.state),
        ),
        dirty_files,
        branch: worktree.branch.clone(),
        path: worktree.path.to_string_lossy().into_owned(),
        removed: false,
    }
}

pub(crate) fn classify(
    branch: Option<&str>,
    base: Option<&str>,
    facts: BranchFacts,
    previous: Option<WorkTreeState>,
) -> WorkTreeState {
    let Some(branch) = branch else {
        return WorkTreeState::Detached;
    };
    if base == Some(branch) {
        return WorkTreeState::Fresh;
    }
    if facts.ahead > 0 {
        return WorkTreeState::Ahead {
            commits: facts.ahead,
        };
    }
    let had_own_commits = facts.made_commits.unwrap_or(matches!(
        previous,
        Some(WorkTreeState::Ahead { .. } | WorkTreeState::Merged)
    ));
    if had_own_commits {
        WorkTreeState::Merged
    } else {
        WorkTreeState::Fresh
    }
}

// Fast-forwards and resets move the ref too; only these subjects record a commit made on it.
fn made_commits(reflog: &str) -> Option<bool> {
    if reflog.trim().is_empty() {
        return None;
    }
    Some(reflog.lines().any(|subject| {
        ["commit", "cherry-pick", "revert"]
            .iter()
            .any(|verb| subject.starts_with(verb))
            || subject.contains(": Merge made by")
    }))
}

pub(crate) fn canonical(path: &Path) -> PathBuf {
    // Windows' `\\?\` verbatim form is refused by git and differs from the paths chats store.
    #[cfg(windows)]
    let found = dunce::canonicalize(path);
    #[cfg(not(windows))]
    let found = std::fs::canonicalize(path);
    if let Ok(path) = found {
        return path;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if parent != path => canonical(parent).join(name),
        _ => path.to_path_buf(),
    }
}

fn written_path(call: &ToolCall) -> Option<&str> {
    match call {
        ToolCall::WriteFile { path, .. } | ToolCall::EditFile { path, .. } => Some(path),
        ToolCall::ApplyPatch { path } => path.as_deref(),
        _ => None,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a branch can move: `HEAD`, `packed-refs` and `refs/heads`, watched as folders.
fn moves_a_branch(event: &notify::Event, in_heads: bool) -> bool {
    if matches!(event.kind, notify::EventKind::Access(_)) {
        return false;
    }
    event.need_rescan()
        || event.paths.is_empty()
        || event.paths.iter().any(|path| {
            path.extension().is_none_or(|end| end != "lock")
                && (in_heads
                    || path
                        .file_name()
                        .is_some_and(|name| name == "HEAD" || name == "packed-refs"))
        })
}

/// Runs a look at one path at most once every `LOOK_APART`. A request made
/// before a look begins is served by it, so the last one always is.
#[derive(Default)]
struct Pace {
    queued: std::sync::atomic::AtomicBool,
    last: tokio::sync::Mutex<Option<tokio::time::Instant>>,
}

impl Pace {
    fn request(self: &Arc<Self>, look: impl Future<Output = ()> + Send + 'static) {
        use std::sync::atomic::Ordering;
        if self.queued.swap(true, Ordering::SeqCst) {
            return;
        }
        let pace = self.clone();
        tokio::spawn(async move {
            let mut last = pace.last.lock().await;
            if let Some(last) = *last {
                tokio::time::sleep_until(last + LOOK_APART).await;
            }
            *last = Some(tokio::time::Instant::now());
            pace.queued.store(false, Ordering::SeqCst);
            look.await;
        });
    }
}

/// One repo's passes: they take turns, each listing the worktrees once it has
/// the turn, so an older listing is never applied over a newer one. A listing
/// serves every request made before it began.
#[derive(Default)]
struct RepoRefresh {
    requested: std::sync::atomic::AtomicU64,
    served: tokio::sync::Mutex<u64>,
}

#[derive(Clone)]
pub struct WorkTrees {
    inner: Arc<Inner>,
}

struct Inner {
    repos: Repos,
    workspace: WorkspaceHost,
    device_id: String,
    listings: Mutex<HashMap<PathBuf, Vec<Worktree>>>,
    refreshing: Mutex<HashMap<PathBuf, Arc<RepoRefresh>>>,
    paces: Mutex<HashMap<(PathBuf, PathBuf), Arc<Pace>>>,
    /// Chats given a worktree here; the published chat list has them a moment later.
    recorded: Mutex<HashSet<String>>,
    shell_starts: Mutex<HashMap<String, Vec<Worktree>>>,
    base_watches: Mutex<HashMap<PathBuf, Vec<FsWatch>>>,
    turn_diff: std::sync::OnceLock<CheckoutDiffSync>,
    #[cfg(test)]
    statuses: std::sync::atomic::AtomicUsize,
}

impl WorkTrees {
    pub fn start(repos: Repos, workspace: WorkspaceHost, device_id: &str) -> Self {
        let work_trees = Self {
            inner: Arc::new(Inner {
                repos,
                workspace,
                device_id: device_id.to_string(),
                listings: Mutex::new(HashMap::new()),
                refreshing: Mutex::new(HashMap::new()),
                paces: Mutex::new(HashMap::new()),
                recorded: Mutex::new(HashSet::new()),
                shell_starts: Mutex::new(HashMap::new()),
                base_watches: Mutex::new(HashMap::new()),
                turn_diff: std::sync::OnceLock::new(),
                #[cfg(test)]
                statuses: std::sync::atomic::AtomicUsize::new(0),
            }),
        };
        let boot = work_trees.clone();
        tokio::spawn(async move { boot.refresh_all().await });
        work_trees
    }

    pub fn set_turn_diff(&self, turn_diff: CheckoutDiffSync) {
        let _ = self.inner.turn_diff.set(turn_diff);
    }

    pub fn note_tool_call(&self, chat_id: &str, call: &ToolCall, finished: bool) {
        let shell = matches!(call, ToolCall::Exec { .. });
        if !finished && !shell {
            return;
        }
        let this = self.clone();
        let chat_id = chat_id.to_string();
        let call = call.clone();
        tokio::spawn(async move {
            if let Err(error) = this.on_tool_call(&chat_id, &call, finished).await {
                tracing::debug!(chat = %chat_id, %error, "work trees: tool call not attributed");
            }
        });
    }

    pub fn note_checkout_changed(&self, root: &Path) {
        let repos: Vec<(PathBuf, bool)> = lock(&self.inner.listings)
            .iter()
            .filter_map(|(main, listing)| {
                let at = listing.iter().position(|worktree| worktree.path == root)?;
                Some((main.clone(), at > 0))
            })
            .collect();
        for (main, linked) in repos {
            self.refresh_soon(main, root.to_path_buf(), linked);
        }
    }

    /// Looks at the worktree at `root`, or, when `root` is the repo's main
    /// folder, at where the branches stand.
    fn refresh_soon(&self, main: PathBuf, root: PathBuf, linked: bool) {
        let pace = lock(&self.inner.paces)
            .entry((main.clone(), root.clone()))
            .or_default()
            .clone();
        let inner = Arc::downgrade(&self.inner);
        pace.request(async move {
            let Some(inner) = inner.upgrade() else { return };
            let this = WorkTrees { inner };
            let refreshed = if linked {
                this.refresh_worktree(&main, &root).await
            } else {
                this.refresh_branches(&main).await
            };
            if let Err(error) = refreshed {
                tracing::debug!(root = %root.display(), %error, "work trees: refresh failed");
            }
        });
    }

    pub async fn select(
        &self,
        chat_id: &str,
        path: Option<&str>,
    ) -> Result<Option<ChatWorkTree>, EngineError> {
        let chat = self
            .inner
            .workspace
            .chat(chat_id)?
            .ok_or_else(|| EngineError::Other(format!("no chat {chat_id}")))?;
        let Some(path) = path else {
            self.record(&chat, None).await?;
            return Ok(None);
        };
        let main = self
            .main_folder(&chat)
            .ok_or_else(|| EngineError::Other("the chat has no folder".into()))?;
        let listing = self.list(&main).await?;
        let wanted = canonical(Path::new(path));
        let worktree = listing
            .iter()
            .skip(1)
            .find(|worktree| worktree.path == wanted)
            .ok_or_else(|| EngineError::Other(format!("{path} is not a worktree of this project")))?
            .clone();
        let work_tree = self
            .observe(&listing, &worktree, chat.work_tree.as_ref())
            .await;
        self.record(&chat, Some(&work_tree)).await?;
        Ok(Some(work_tree))
    }

    async fn record(
        &self,
        chat: &Chat,
        work_tree: Option<&ChatWorkTree>,
    ) -> Result<(), EngineError> {
        self.inner
            .workspace
            .set_chat_work_tree(&chat.id, work_tree)?;
        if work_tree.is_some() {
            lock(&self.inner.recorded).insert(chat.id.clone());
        }
        if work_tree.is_some_and(|work_tree| work_tree.removed) {
            return Ok(());
        }
        let Some(source) = work_tree
            .map(|work_tree| work_tree.path.as_str())
            .or(chat.cwd.as_deref())
        else {
            return Ok(());
        };
        let stamped = chat.source_context.as_ref().is_some_and(|context| {
            context.cwd == source
                && work_tree.is_none_or(|work_tree| {
                    work_tree.branch.as_deref() == Some(context.branch.as_str())
                })
        });
        if !stamped && let Some(context) = self.inner.repos.source_context(source).await {
            self.inner
                .workspace
                .set_chat_source_context(&chat.id, &context)?;
        }
        Ok(())
    }

    pub async fn annotate_refs(
        &self,
        repo_path: &Path,
        refs: &mut [zeron_proto::RepoRef],
    ) -> Result<(), EngineError> {
        if refs.iter().all(|row| row.worktree_path.is_none()) {
            return Ok(());
        }
        let listing = self.list(&canonical(repo_path)).await?;
        let observed = futures::future::join_all(
            listing
                .iter()
                .skip(1)
                .filter(|worktree| worktree.branch.is_some())
                .map(|worktree| self.observe(&listing, worktree, None)),
        )
        .await;
        for row in refs {
            let Some(path) = row.worktree_path.as_deref() else {
                continue;
            };
            let path = canonical(Path::new(path)).to_string_lossy().into_owned();
            if let Some(work_tree) = observed.iter().find(|work_tree| work_tree.path == path) {
                row.work_tree_state = Some(work_tree.state);
                row.dirty_files = work_tree.dirty_files;
            }
        }
        Ok(())
    }

    async fn on_tool_call(
        &self,
        chat_id: &str,
        call: &ToolCall,
        finished: bool,
    ) -> Result<(), EngineError> {
        if !matches!(call, ToolCall::Exec { .. } | ToolCall::ApplyPatch { .. })
            && written_path(call).is_none()
        {
            return Ok(());
        }
        let Some(chat) = self.inner.workspace.chat(chat_id)? else {
            return Ok(());
        };
        if chat.device_id != self.inner.device_id {
            return Ok(());
        }
        let Some(main) = self.main_folder(&chat) else {
            return Ok(());
        };
        if !finished {
            // Per-chat baseline: another chat's shell may re-list the shared cache meanwhile.
            let known = lock(&self.inner.listings).get(&main).cloned();
            let before = match known {
                Some(listing) => listing,
                None => self.list(&main).await?,
            };
            lock(&self.inner.shell_starts)
                .entry(chat_id.to_string())
                .or_insert(before);
            return Ok(());
        }
        let attributed = match call {
            ToolCall::Exec { command } => {
                let before = lock(&self.inner.shell_starts)
                    .remove(chat_id)
                    .or_else(|| lock(&self.inner.listings).get(&main).cloned());
                let after = self.refresh_listed(&main).await?;
                before.and_then(|before| worktree_made_by(command, &before, &after).cloned())
            }
            call => match written_path(call) {
                Some(path) => {
                    let path = match chat.cwd.as_deref() {
                        Some(cwd) => Path::new(cwd).join(path),
                        None => PathBuf::from(path),
                    };
                    let path = canonical(&path);
                    let known = lock(&self.inner.listings).get(&main).cloned();
                    let listing = match known {
                        Some(listing) if !in_unlisted_worktree(&path, &listing) => listing,
                        _ => self.list(&main).await?,
                    };
                    worktree_holding(&path, &listing).cloned()
                }
                None => None,
            },
        };
        if let Some(worktree) = attributed {
            let own_folder = chat.cwd.as_deref().map(|cwd| canonical(Path::new(cwd)));
            let current = chat.live_work_tree();
            let moved =
                current.is_none_or(|current| canonical(Path::new(&current.path)) != worktree.path);
            if own_folder.as_ref() != Some(&worktree.path) && moved {
                let listing = lock(&self.inner.listings)
                    .get(&main)
                    .cloned()
                    .unwrap_or_default();
                let work_tree = self.observe(&listing, &worktree, None).await;
                self.record(&chat, Some(&work_tree)).await?;
                if let (Some(turn_diff), Some(head)) =
                    (self.inner.turn_diff.get(), worktree.head.as_deref())
                {
                    turn_diff.note_turn_moved(chat_id, &worktree.path, head);
                }
            }
        }
        let chat = self.inner.workspace.chat(chat_id)?;
        if let Some(own) = chat.as_ref().and_then(Chat::live_work_tree) {
            self.refresh_soon(main, canonical(Path::new(&own.path)), true);
        }
        Ok(())
    }

    async fn refresh_all(&self) {
        let Ok(chats) = self.inner.workspace.read_chats() else {
            return;
        };
        let mut mains: Vec<PathBuf> = chats
            .iter()
            .filter(|chat| chat.device_id == self.inner.device_id && chat.work_tree.is_some())
            .filter_map(|chat| self.main_folder(chat))
            .collect();
        mains.sort();
        mains.dedup();
        for main in mains {
            self.refresh_repo(&main).await;
        }
    }

    fn repo(&self, main: &Path) -> Arc<RepoRefresh> {
        lock(&self.inner.refreshing)
            .entry(main.to_path_buf())
            .or_default()
            .clone()
    }

    /// `git status` in every worktree a chat of this repo holds. Like the
    /// other refreshes it returns once the chats reflect a listing taken after
    /// the call.
    async fn refresh_repo(&self, main: &Path) {
        let mut counted = HashMap::new();
        for (_, path) in self.holders(main) {
            if let std::collections::hash_map::Entry::Vacant(entry) = counted.entry(path) {
                let dirty = self.dirty_files(entry.key()).await;
                entry.insert(dirty);
            }
        }
        let repo = self.repo(main);
        let _turn = repo.served.lock().await;
        if let Err(error) = self.refresh_pass(main, &counted, true).await {
            tracing::debug!(repo = %main.display(), %error, "work trees: refresh failed");
        }
    }

    async fn refresh_worktree(&self, main: &Path, root: &Path) -> Result<(), EngineError> {
        if !self.holders(main).iter().any(|(_, path)| path == root) {
            return Ok(());
        }
        let counted = HashMap::from([(root.to_path_buf(), self.dirty_files(root).await)]);
        let repo = self.repo(main);
        let _turn = repo.served.lock().await;
        self.refresh_pass(main, &counted, false).await.map(drop)
    }

    async fn refresh_branches(&self, main: &Path) -> Result<(), EngineError> {
        let repo = self.repo(main);
        let _turn = repo.served.lock().await;
        if self.holders(main).is_empty() {
            self.watch_base(main, false).await;
            return Ok(());
        }
        self.refresh_pass(main, &HashMap::new(), true)
            .await
            .map(drop)
    }

    async fn refresh_listed(&self, main: &Path) -> Result<Vec<Worktree>, EngineError> {
        use std::sync::atomic::Ordering;
        let repo = self.repo(main);
        let request = repo.requested.fetch_add(1, Ordering::SeqCst) + 1;
        let mut served = repo.served.lock().await;
        let known = lock(&self.inner.listings).get(main).cloned();
        if let Some(listing) = known.filter(|_| *served >= request) {
            return Ok(listing);
        }
        let serving = repo.requested.load(Ordering::SeqCst);
        let listing = self.refresh_pass(main, &HashMap::new(), false).await?;
        *served = serving;
        Ok(listing)
    }

    /// The chats of this repo that hold a worktree, each with its folder.
    fn holders(&self, main: &Path) -> Vec<(Chat, PathBuf)> {
        let here = |chat: &Chat| chat.device_id == self.inner.device_id;
        let mut ids = lock(&self.inner.recorded).clone();
        ids.extend(
            self.inner
                .workspace
                .watch_chats()
                .borrow()
                .iter()
                .filter(|chat| chat.work_tree.is_some() && here(chat))
                .map(|chat| chat.id.clone()),
        );
        ids.iter()
            .filter_map(|id| self.inner.workspace.chat(id).ok().flatten())
            .filter(|chat| here(chat) && self.main_folder(chat).as_deref() == Some(main))
            .filter_map(|chat| {
                let path = canonical(Path::new(&chat.work_tree.as_ref()?.path));
                Some((chat, path))
            })
            .collect()
    }

    /// Writes what a listing taken now says to the chats: a worktree that is
    /// gone or changed its branch, the dirty counts in `counted`, and with
    /// `branches` where every held branch stands. Runs with the repo's turn held.
    async fn refresh_pass(
        &self,
        main: &Path,
        counted: &HashMap<PathBuf, u32>,
        branches: bool,
    ) -> Result<Vec<Worktree>, EngineError> {
        let chats = self.holders(main);
        let live = chats
            .iter()
            .any(|(chat, _)| chat.live_work_tree().is_some());
        self.watch_base(main, live).await;
        let listing = self.list(main).await?;
        let mut facts: HashMap<PathBuf, BranchFacts> = HashMap::new();
        for (chat, path) in chats {
            let Some(current) = chat.work_tree.as_ref() else {
                continue;
            };
            let next = match listing
                .iter()
                .skip(1)
                .find(|worktree| worktree.path == path)
            {
                Some(worktree) => {
                    let counted = counted.get(&path).copied();
                    let same = !current.removed && worktree.branch == current.branch;
                    if same && !branches && counted.is_none() {
                        continue;
                    }
                    let facts = match facts.get(&path) {
                        Some(facts) => *facts,
                        None => {
                            let found = self.branch_facts(&listing, worktree).await;
                            facts.insert(path.clone(), found);
                            found
                        }
                    };
                    let dirty_files = match counted {
                        Some(count) => count,
                        None if current.removed => self.dirty_files(&path).await,
                        None => current.dirty_files,
                    };
                    describe(&listing, worktree, facts, dirty_files, Some(current))
                }
                None => ChatWorkTree {
                    removed: true,
                    ..current.clone()
                },
            };
            // The chat may have moved to another worktree since it was read.
            let moved = || -> Result<bool, EngineError> {
                let now = self.inner.workspace.chat(&chat.id)?;
                Ok(now.is_none_or(|now| now.work_tree != chat.work_tree))
            };
            if &next != current && !moved()? {
                self.record(&chat, Some(&next)).await?;
            }
        }
        Ok(listing)
    }

    // A merge into base from a shell outside Zeron touches no worktree that diff-sync watches.
    async fn watch_base(&self, main: &Path, wanted: bool) {
        if !wanted {
            lock(&self.inner.base_watches).remove(main);
            return;
        }
        if lock(&self.inner.base_watches).contains_key(main) {
            return;
        }
        let git_dir = main.join(".git");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let Ok(watches) = tokio::task::spawn_blocking(move || {
            if !git_dir.is_dir() {
                return Vec::new();
            }
            let hub = FsWatchHub::global();
            [
                (git_dir.clone(), notify::RecursiveMode::NonRecursive),
                (git_dir.join("refs/heads"), notify::RecursiveMode::Recursive),
            ]
            .into_iter()
            .map(|(path, mode)| {
                let tx = tx.clone();
                let in_heads = matches!(mode, notify::RecursiveMode::Recursive);
                hub.watch(&path, mode, move |event| {
                    if moves_a_branch(event, in_heads) {
                        let _ = tx.send(());
                    }
                })
            })
            .collect()
        })
        .await
        else {
            return;
        };
        lock(&self.inner.base_watches).insert(main.to_path_buf(), watches);
        let inner = Arc::downgrade(&self.inner);
        let main = main.to_path_buf();
        tokio::spawn(async move {
            while rx.recv().await.is_some() {
                while let Ok(Some(())) = tokio::time::timeout(BASE_WATCH_DEBOUNCE, rx.recv()).await
                {
                }
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                WorkTrees { inner }.branches_moved(main.clone()).await;
            }
        });
    }

    fn branches_moved(self, main: PathBuf) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async move {
            if let Err(error) = self.refresh_branches(&main).await {
                tracing::debug!(repo = %main.display(), %error, "work trees: refresh failed");
            }
        })
    }

    async fn observe(
        &self,
        listing: &[Worktree],
        worktree: &Worktree,
        previous: Option<&ChatWorkTree>,
    ) -> ChatWorkTree {
        let facts = self.branch_facts(listing, worktree).await;
        let dirty_files = self.dirty_files(&worktree.path).await;
        describe(listing, worktree, facts, dirty_files, previous)
    }

    async fn branch_facts(&self, listing: &[Worktree], worktree: &Worktree) -> BranchFacts {
        let (Some(main), Some(base), Some(branch)) =
            (listing.first(), base_of(listing), &worktree.branch)
        else {
            return BranchFacts::NONE;
        };
        if branch == base {
            return BranchFacts::NONE;
        }
        let main = main.path.as_path();
        let range = format!("{base}..refs/heads/{branch}");
        let ahead = self
            .inner
            .repos
            .git(&["rev-list", "--count", &range], Some(main))
            .await
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(0);
        let committed = if ahead > 0 {
            Some(true)
        } else {
            let reflog = self
                .inner
                .repos
                .git(
                    &[
                        "reflog",
                        "show",
                        "--format=%gs",
                        &format!("refs/heads/{branch}"),
                    ],
                    Some(main),
                )
                .await
                .unwrap_or_default();
            made_commits(&reflog)
        };
        BranchFacts {
            ahead,
            made_commits: committed,
        }
    }

    async fn dirty_files(&self, path: &Path) -> u32 {
        #[cfg(test)]
        self.inner
            .statuses
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // No index write, or diff-sync's watch would loop on this probe.
        self.inner
            .repos
            .git(
                &["--no-optional-locks", "status", "--porcelain"],
                Some(path),
            )
            .await
            .map(|out| out.lines().filter(|line| !line.is_empty()).count() as u32)
            .unwrap_or(0)
    }

    async fn list(&self, main: &Path) -> Result<Vec<Worktree>, EngineError> {
        let out = self
            .inner
            .repos
            .git(&["worktree", "list", "--porcelain"], Some(main))
            .await?;
        let listing = parse_worktree_list(&out);
        lock(&self.inner.listings).insert(main.to_path_buf(), listing.clone());
        Ok(listing)
    }

    fn main_folder(&self, chat: &Chat) -> Option<PathBuf> {
        let space = chat
            .space_id
            .as_deref()
            .and_then(|id| self.inner.workspace.space(id).ok().flatten())
            .map(|space| space.path);
        space
            .or_else(|| chat.cwd.clone())
            .map(|path| canonical(Path::new(&path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(ahead: u32, made: Option<bool>) -> BranchFacts {
        BranchFacts {
            ahead,
            made_commits: made,
        }
    }

    #[test]
    fn classify_tells_fresh_from_merged_by_the_branch_history() {
        let ahead = WorkTreeState::Ahead { commits: 2 };
        assert_eq!(
            classify(None, Some("main"), facts(3, None), None),
            WorkTreeState::Detached
        );
        assert_eq!(
            classify(Some("main"), Some("main"), facts(0, Some(true)), None),
            WorkTreeState::Fresh
        );
        assert_eq!(
            classify(Some("feat/x"), Some("main"), facts(2, Some(true)), None),
            ahead
        );
        assert_eq!(
            classify(Some("feat/x"), Some("main"), facts(0, Some(true)), None),
            WorkTreeState::Merged
        );
        assert_eq!(
            classify(
                Some("feat/x"),
                Some("main"),
                facts(0, Some(false)),
                Some(ahead)
            ),
            WorkTreeState::Fresh,
            "a reflog with no commit of the branch's own beats the memory"
        );
        assert_eq!(
            classify(Some("feat/x"), Some("main"), facts(0, None), Some(ahead)),
            WorkTreeState::Merged
        );
        assert_eq!(
            classify(Some("feat/x"), Some("main"), facts(0, None), None),
            WorkTreeState::Fresh
        );
    }

    fn git(cwd: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@test")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@test")
            .output()
            .expect("git spawns");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    struct Lab {
        _dir: tempfile::TempDir,
        main: PathBuf,
        work_trees: WorkTrees,
        workspace: WorkspaceHost,
    }

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let main = canonical(&dir.path().join("repo"));
            std::fs::create_dir_all(&main).unwrap();
            git(&main, &["init", "-q", "-b", "main"]);
            std::fs::write(main.join("a.txt"), "a\n").unwrap();
            git(&main, &["add", "."]);
            git(&main, &["commit", "-q", "-m", "first"]);
            let workspace = WorkspaceHost::open(
                Arc::new(zeron_sync::DocsStore::open(dir.path().join("store")).unwrap()),
                crate::workspace_host::WorkspaceHostConfig {
                    device_id: "dev".into(),
                    device_name: "Dev".into(),
                    platform: "macos".into(),
                    org_id: "org".into(),
                    user_id: "user".into(),
                    edge: None,
                    local_only: true,
                    settle_after_days: zeron_proto::SETTLE_AFTER_DAYS_DEFAULT,
                },
            )
            .unwrap();
            let path = main.to_string_lossy().into_owned();
            workspace
                .create_space("space", "dev", &path, None, true)
                .unwrap();
            for chat in ["one", "two"] {
                workspace
                    .create_chat(chat, Some("space"), Some("dev"), None, Some(path.clone()))
                    .unwrap();
            }
            let repos =
                Repos::with_worktrees_root(&dir.path().join("data"), "dev", dir.path().join("wt"));
            let work_trees = WorkTrees::start(repos, workspace.clone(), "dev");
            Lab {
                _dir: dir,
                main,
                work_trees,
                workspace,
            }
        }

        fn add_worktree(&self, name: &str) -> PathBuf {
            let path = self.main.join(".maestro/worktree").join(name);
            git(
                &self.main,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("feat/{name}"),
                    path.to_str().unwrap(),
                    "main",
                ],
            );
            canonical(&path)
        }

        async fn shell(&self, chat: &str, command: &str, run: impl FnOnce()) {
            let call = ToolCall::Exec {
                command: command.into(),
            };
            self.work_trees
                .on_tool_call(chat, &call, false)
                .await
                .unwrap();
            run();
            self.work_trees
                .on_tool_call(chat, &call, true)
                .await
                .unwrap();
        }

        async fn tool(&self, chat: &str, call: ToolCall) {
            self.work_trees
                .on_tool_call(chat, &call, true)
                .await
                .unwrap();
        }

        fn work_tree(&self, chat: &str) -> Option<ChatWorkTree> {
            self.workspace.chat(chat).unwrap().unwrap().work_tree
        }

        fn statuses(&self) -> usize {
            self.work_trees
                .inner
                .statuses
                .load(std::sync::atomic::Ordering::SeqCst)
        }

        async fn holder(&self, name: &str) -> (String, PathBuf) {
            let chat = format!("holds-{name}");
            let cwd = self.main.to_string_lossy().into_owned();
            self.workspace
                .create_chat(&chat, Some("space"), Some("dev"), None, Some(cwd))
                .unwrap();
            let path = self.add_worktree(name);
            self.work_trees.select(&chat, path.to_str()).await.unwrap();
            (chat, path)
        }
    }

    fn write(path: &Path) -> ToolCall {
        ToolCall::WriteFile {
            path: path.to_string_lossy().into_owned(),
            content: None,
        }
    }

    #[tokio::test]
    async fn writes_and_named_new_worktrees_attribute_the_chat() {
        let lab = Lab::new();
        let x = lab.main.join(".maestro/worktree/x");

        let call_one = ToolCall::Exec {
            command: "git worktree add -b feat/x .maestro/worktree/x main".into(),
        };
        lab.work_trees
            .on_tool_call("one", &call_one, false)
            .await
            .unwrap();
        lab.shell("two", "cargo check", || {
            lab.add_worktree("x");
        })
        .await;
        lab.work_trees
            .on_tool_call("one", &call_one, true)
            .await
            .unwrap();
        let one = lab.work_tree("one").expect("the shell that named x");
        assert_eq!(Path::new(&one.path), canonical(&x));
        assert_eq!(one.branch.as_deref(), Some("feat/x"));
        assert_eq!(one.state, WorkTreeState::Fresh);
        assert_eq!(lab.work_tree("two"), None);

        lab.tool(
            "two",
            ToolCall::ReadFile {
                path: x.join("a.txt").to_string_lossy().into_owned(),
            },
        )
        .await;
        assert_eq!(lab.work_tree("two"), None, "reads never attribute");

        lab.tool("one", write(&lab.main.join("notes.txt"))).await;
        assert_eq!(
            lab.work_tree("one").map(|w| w.path),
            Some(one.path.clone()),
            "a write under the main folder keeps the worktree"
        );

        lab.tool("two", write(&x.join("b.txt"))).await;
        assert_eq!(lab.work_tree("two").map(|w| w.path), Some(one.path.clone()));

        let y = lab.add_worktree("y");
        lab.tool("one", write(&y.join("c.txt"))).await;
        assert_eq!(
            lab.work_tree("one").map(|w| PathBuf::from(w.path)),
            Some(y.clone()),
            "a write in another worktree moves the chat there"
        );

        lab.shell("two", "ls", || {
            git(
                &lab.main,
                &["worktree", "remove", "--force", y.to_str().unwrap()],
            );
        })
        .await;
        let gone = lab.work_tree("one").unwrap();
        assert!(gone.removed);
        assert_eq!(gone.branch.as_deref(), Some("feat/y"));
    }

    #[tokio::test]
    async fn reads_run_no_git_status_in_any_worktree() {
        let lab = Lab::new();
        let (chat, path) = lab.holder("w0").await;
        for n in 1..10 {
            lab.holder(&format!("w{n}")).await;
        }
        let before = lab.statuses();
        for _ in 0..20 {
            lab.tool(
                &chat,
                ToolCall::ReadFile {
                    path: path.join("a.txt").to_string_lossy().into_owned(),
                },
            )
            .await;
        }
        assert_eq!(lab.statuses() - before, 0, "git status runs for 20 reads");
    }

    #[tokio::test(start_paused = true)]
    async fn looks_at_one_path_are_spaced_and_serve_the_last_request() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let pace = Arc::new(Pace::default());
        let asked = Arc::new(AtomicUsize::new(0));
        let looks = Arc::new(Mutex::new(Vec::new()));
        let started = tokio::time::Instant::now();
        for n in 1..=20 {
            asked.store(n, Ordering::SeqCst);
            let (asked, looks) = (asked.clone(), looks.clone());
            pace.request(async move {
                let at = started.elapsed().as_secs();
                lock(&looks).push((at, asked.load(Ordering::SeqCst)));
                tokio::time::sleep(Duration::from_secs(1)).await;
            });
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(*lock(&looks), [(0, 1), (5, 13), (10, 20)]);
    }

    #[tokio::test]
    async fn state_follows_commits_merges_and_dirty_files() {
        let lab = Lab::new();
        let x = lab.add_worktree("x");
        lab.tool("one", write(&x.join("a.txt"))).await;
        assert_eq!(lab.work_tree("one").unwrap().state, WorkTreeState::Fresh);

        git(&lab.main, &["commit", "-q", "--allow-empty", "-m", "base"]);
        git(&x, &["merge", "-q", "--ff-only", "main"]);
        lab.work_trees.refresh_repo(&lab.main).await;
        assert_eq!(
            lab.work_tree("one").unwrap().state,
            WorkTreeState::Fresh,
            "a fast-forward to base is not work of the branch's own"
        );

        std::fs::write(x.join("a.txt"), "changed\n").unwrap();
        git(&x, &["commit", "-q", "-am", "change"]);
        lab.work_trees.refresh_repo(&lab.main).await;
        assert_eq!(
            lab.work_tree("one").unwrap().state,
            WorkTreeState::Ahead { commits: 1 }
        );

        std::fs::write(x.join("left.txt"), "dirty\n").unwrap();
        lab.work_trees
            .refresh_worktree(&lab.main, &x)
            .await
            .unwrap();
        let counted = lab.statuses();
        git(&lab.main, &["merge", "-q", "--no-edit", "feat/x"]);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while lab.work_tree("one").unwrap().state != WorkTreeState::Merged {
            assert!(
                tokio::time::Instant::now() < deadline,
                "a merge in the main folder refreshes the badge without a tool call"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let merged = lab.work_tree("one").unwrap();
        assert_eq!(merged.state, WorkTreeState::Merged);
        assert_eq!(merged.dirty_files, 1);
        assert_eq!(lab.statuses(), counted, "a moved branch counts no files");

        let mut refs = vec![zeron_proto::RepoRef {
            name: "feat/x".into(),
            worktree_path: Some(x.to_string_lossy().into_owned()),
            ..Default::default()
        }];
        lab.work_trees
            .annotate_refs(&lab.main, &mut refs)
            .await
            .unwrap();
        assert_eq!(refs[0].work_tree_state, Some(WorkTreeState::Merged));
        assert_eq!(refs[0].dirty_files, 1);

        let picked = lab
            .work_trees
            .select("two", Some(x.to_str().unwrap()))
            .await
            .unwrap();
        assert_eq!(picked.map(|w| w.state), Some(WorkTreeState::Merged));
        lab.work_trees.select("two", None).await.unwrap();
        assert_eq!(lab.work_tree("two"), None);
    }
}
