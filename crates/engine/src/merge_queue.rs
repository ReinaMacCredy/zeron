//! One queue of finished branches per project: they are put together in a
//! worktree of their own, checked once as a batch and fast-forwarded into the
//! target branch. What the engine alone decides, so no agent can talk it round:
//! which code a check result speaks for, whether the person approved, and
//! whether a batch may land. Nothing here pushes.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore, watch};
use tokio_util::sync::CancellationToken;
use zeron_proto::{Device, UserInputAnswer};

use crate::commands::Commands;
use crate::compare::git;
use crate::project_actions::persist_json;
use crate::work_trees::{canonical, parse_worktree_list};
use crate::{EngineError, now_ms};

mod devices;

pub use devices::{Call, Pace, Place, Tell};
use devices::{Job, Remote, Step, Stray, Wait};

const STORE_FILE: &str = "merge-queue.json";
const STORE_VERSION: u32 = 1;
const PROJECT_FILE: &str = "zeron.json";
const MAX_CHECKS: usize = 20;
const MAX_COMMAND_CHARS: usize = 2000;
const KEPT_RESULTS: usize = 200;
const KEPT_ENTRIES: usize = 50;
const KEPT_ASKS: usize = 20;
const CHECK_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const LOG_TAIL: usize = 3000;
const KEPT_LANDED: usize = 10;
const PICTURE_BYTES: u64 = 32 * 1024 * 1024;
/// The most the app decodes on a side.
const PICTURE_SIDE: u32 = 8192;

pub const ASK_ID: &str = "merge-queue:";
pub const ALLOW: &str = "Allow";
pub const MERGE: &str = "Merge";
pub const LET_THROUGH: &str = "Let it through";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heavy: bool,
    /// Ids of the devices it may run on, the whole list; empty is this device alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<String>,
}

impl Check {
    fn runs_on(&self, device: &str, here: &str) -> bool {
        if self.devices.is_empty() {
            device == here
        } else {
            self.devices.iter().any(|id| id == device)
        }
    }
}

/// A check as the managing chat proposes it. Without a `command` it stands for
/// the project's own check of that name, with what it gives here changed.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedCheck {
    name: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    paths: Option<Vec<String>>,
    #[serde(default)]
    heavy: Option<bool>,
    #[serde(default)]
    devices: Option<Vec<String>>,
}

impl ProposedCheck {
    fn over(self, base: Option<&Check>) -> Result<Check, String> {
        let command = self
            .command
            .or_else(|| base.map(|check| check.command.clone()))
            .ok_or_else(|| {
                format!(
                    "the project has no check named {}: give its `command`",
                    self.name
                )
            })?;
        let old = |pick: fn(&Check) -> Vec<String>| base.map(pick).unwrap_or_default();
        Ok(Check {
            name: self.name,
            command,
            paths: self.paths.unwrap_or_else(|| old(|c| c.paths.clone())),
            heavy: self.heavy.unwrap_or_else(|| base.is_some_and(|c| c.heavy)),
            devices: self.devices.unwrap_or_else(|| old(|c| c.devices.clone())),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EntryState {
    Waiting,
    Returned {
        reason: String,
        /// The person sent it back, from the Git page.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_person: bool,
        #[serde(default)]
        at: i64,
    },
    Merged {
        commit: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub branch: String,
    pub commit: String,
    pub chat: String,
    pub asked: String,
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: i64,
    pub state: EntryState,
    /// When the person said yes to exactly this commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<i64>,
    /// Lines it adds and removes against the target, as handed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    /// The person undid a merge of this branch: it lands again only on a new yes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    /// The queue's own copies of what the change looks like, at `commit`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PictureKind {
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    pub kind: PictureKind,
    pub path: String,
    pub w: u32,
    pub h: u32,
    pub commit: String,
}

/// Pictures handed in by path, before they are copied.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub before: Option<PathBuf>,
    pub after: Option<PathBuf>,
}

impl Shown {
    pub fn is_empty(&self) -> bool {
        self.before.is_none() && self.after.is_none()
    }
}

impl Entry {
    /// Whether it waits for the person's yes to exactly this commit.
    pub fn needs_yes(&self) -> bool {
        (self.visible || self.undone) && self.approved_at.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Batch {
    base: String,
    entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    commit: String,
    tree: String,
    base: String,
    checks: Vec<Check>,
    done: usize,
    started_at: i64,
    /// The check running now: its log grows while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    now: Option<Now>,
    /// Since when, and why, the check at `done` has no device to run on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait: Option<Wait>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Now {
    log: String,
    on_target: bool,
    #[serde(default)]
    step: Step,
    started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote: Option<Remote>,
}

/// A batch that landed, kept so the person still sees what went in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LandedBatch {
    commit: String,
    base: String,
    target: String,
    entries: Vec<String>,
    fixes: Vec<String>,
    checks: Vec<Value>,
    at: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckResult {
    tree: String,
    commit: String,
    name: String,
    command: String,
    passed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    flaky: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    log: String,
    duration_ms: u64,
    /// `None` is from before checks ran on other devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<Place>,
}

impl CheckResult {
    fn of(&self, check: &Check) -> bool {
        self.name == check.name && self.command == check.command
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Waiver {
    tree: String,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "for", rename_all = "camelCase")]
pub enum AskKind {
    Checks { checks: Vec<Check> },
    Merge { entries: Vec<(String, String)> },
    Waive { tree: String, name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ask {
    chat: String,
    request_id: String,
    kind: AskKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    root: PathBuf,
    home: PathBuf,
    target: String,
    #[serde(default)]
    manager: Option<String>,
    /// The copy the person allowed; `zeron.json` only proposes.
    #[serde(default)]
    checks: Option<Vec<Check>>,
    #[serde(default)]
    last_id: u64,
    #[serde(default)]
    entries: Vec<Entry>,
    #[serde(default)]
    batch: Option<Batch>,
    #[serde(default)]
    run: Option<Run>,
    #[serde(default)]
    results: Vec<CheckResult>,
    #[serde(default)]
    waived: Vec<Waiver>,
    #[serde(default)]
    asks: Vec<Ask>,
    #[serde(default)]
    landed: Vec<LandedBatch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    strays: Vec<Stray>,
    /// By device: the folder there in which the project's setup has run.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    ready: BTreeMap<String, String>,
    /// This device's id.
    #[serde(skip)]
    here: String,
}

impl Project {
    fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    fn device_of<'a>(&'a self, result: &'a CheckResult) -> &'a str {
        result
            .device
            .as_ref()
            .map_or(self.here.as_str(), |device| &device.id)
    }

    /// Whether the check's own command gave this result, on a device it is allowed on.
    fn counts(&self, result: &CheckResult, check: &Check) -> bool {
        result.of(check) && check.runs_on(self.device_of(result), &self.here)
    }

    fn latest(&self, check: &Check, tree: &str) -> Option<&CheckResult> {
        self.results
            .iter()
            .rev()
            .find(|result| result.tree == tree && self.counts(result, check))
    }

    /// The latest result one device gave: only there is a red on the target the same red.
    fn ran(&self, check: &Check, tree: &str, device: &str) -> Option<&CheckResult> {
        self.results.iter().rev().find(|result| {
            result.of(check) && result.tree == tree && self.device_of(result) == device
        })
    }

    /// How the target alone, at `base`, did where `result` came from.
    fn on_target(&self, check: &Check, result: &CheckResult, base: &str) -> Option<bool> {
        self.results
            .iter()
            .rev()
            .find(|old| {
                old.of(check) && old.commit == base && self.device_of(old) == self.device_of(result)
            })
            .map(|old| old.passed)
    }

    fn batch_dir(&self) -> PathBuf {
        self.home.join("batch")
    }

    fn check_dir(&self) -> PathBuf {
        self.home.join("check")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueueFile {
    version: u32,
    #[serde(default)]
    projects: BTreeMap<String, Project>,
}

struct Inner {
    path: PathBuf,
    logs: PathBuf,
    state: Mutex<QueueFile>,
    /// One batch is put together, checked for landing or landed at a time.
    gate: tokio::sync::Mutex<()>,
    here: Place,
    devices: watch::Receiver<Vec<Device>>,
    call: Mutex<Option<Call>>,
    pace: Mutex<Pace>,
    /// One heavy check at a time on each device.
    heavy: Mutex<HashMap<String, Arc<Semaphore>>>,
    /// A device may have become free for a heavy check.
    freed: Arc<Notify>,
    lanes: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    stray: Arc<Notify>,
    sweeping: std::sync::Once,
    running: Mutex<HashMap<String, CancellationToken>>,
    /// Bumped on every change the store keeps.
    changed: watch::Sender<u64>,
    /// The projects whose queue waits for the person, once something follows it.
    waits: watch::Sender<Vec<String>>,
    following: std::sync::Once,
}

#[derive(Clone)]
pub struct MergeQueue {
    inner: Arc<Inner>,
}

pub struct Submission {
    pub branch: String,
    pub chat: String,
    pub asked: String,
    pub visible: bool,
    pub note: Option<String>,
    pub shown: Shown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub commit: String,
    pub target: String,
    pub entries: Vec<Entry>,
    /// Commits of the batch that belong to no branch handed in: the manager's own fixes.
    pub fixes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Standing {
    Passed,
    Waived,
    Failed { log: String },
    Missing,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn short(commit: &str) -> &str {
    commit.get(..9).unwrap_or(commit)
}

async fn rev(dir: &Path, spec: &str) -> Result<String, String> {
    git(dir, &["rev-parse", "-q", "--verify", spec])
        .await
        .map_err(|_| format!("{spec} is not a commit in {}", dir.display()))
}

async fn is_ancestor(dir: &Path, old: &str, new: &str) -> bool {
    git(dir, &["merge-base", "--is-ancestor", old, new])
        .await
        .is_ok()
}

async fn changed(dir: &Path, from: &str, to: &str) -> Result<Vec<String>, String> {
    let names = git(dir, &["diff", "--no-renames", "--name-only", from, to]).await?;
    Ok(names.lines().map(str::to_owned).collect())
}

/// Lines added and removed over `range`; binary files count for none.
async fn numstat(dir: &Path, range: &str) -> (Option<u64>, Option<u64>) {
    let Ok(lines) = git(dir, &["diff", "--numstat", "--no-renames", range]).await else {
        return (None, None);
    };
    let (mut added, mut removed) = (0, 0);
    for line in lines.lines() {
        let mut parts = line.split('\t');
        added += parts
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
        removed += parts
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
    }
    (Some(added), Some(removed))
}

async fn merging(dir: &Path) -> bool {
    rev(dir, "MERGE_HEAD").await.is_ok()
}

/// Merges into the batch worktree; `Some` names the files left in conflict.
async fn merge_in(dir: &Path, commit: &str, message: &str) -> Result<Option<Vec<String>>, String> {
    let Err(error) = git(dir, &["merge", "--no-ff", "-m", message, commit]).await else {
        return Ok(None);
    };
    if !merging(dir).await {
        return Err(error);
    }
    let files = git(dir, &["diff", "--name-only", "--diff-filter=U"]).await?;
    if files.is_empty() {
        return Err(error);
    }
    Ok(Some(files.lines().map(str::to_owned).collect()))
}

/// Only a worktree this queue made for this project is ever reset.
async fn own_worktree(root: &Path, dir: &Path) -> Result<(), String> {
    let listing = git(root, &["worktree", "list", "--porcelain"]).await?;
    let wanted = canonical(dir);
    if parse_worktree_list(&listing)
        .iter()
        .skip(1)
        .any(|worktree| worktree.path == wanted)
    {
        return Ok(());
    }
    Err(format!(
        "{} exists but is not a worktree of this project: move it away, then try again",
        dir.display()
    ))
}

/// Puts `dir` at `commit`, making the worktree when it is missing (`true`).
async fn check_out(root: &Path, dir: &Path, commit: &str, clean: bool) -> Result<bool, String> {
    if dir.exists() {
        own_worktree(root, dir).await?;
        git(dir, &["reset", "-q", "--hard"]).await?;
        if clean {
            git(dir, &["clean", "-fdq"]).await?;
        }
        git(dir, &["checkout", "-q", "--detach", commit]).await?;
        return Ok(false);
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    git(root, &["worktree", "prune"]).await?;
    let path = dir.to_string_lossy();
    git(root, &["worktree", "add", "-q", "--detach", &path, commit]).await?;
    Ok(true)
}

async fn default_target(root: &Path) -> Result<String, String> {
    if let Ok(remote) = git(
        root,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
        && let Some((_, branch)) = remote.split_once('/')
        && rev(root, &format!("refs/heads/{branch}")).await.is_ok()
    {
        return Ok(branch.to_owned());
    }
    for branch in ["main", "master"] {
        if rev(root, &format!("refs/heads/{branch}")).await.is_ok() {
            return Ok(branch.to_owned());
        }
    }
    git(root, &["symbolic-ref", "-q", "--short", "HEAD"])
        .await
        .map_err(|_| "this project has no branch to merge into: name one with target".to_owned())
}

fn patterns(paths: &[String]) -> Result<ignore::gitignore::Gitignore, String> {
    let mut builder = ignore::gitignore::GitignoreBuilder::new("");
    for path in paths {
        builder
            .add_line(None, path)
            .map_err(|e| format!("bad path pattern {path}: {e}"))?;
    }
    builder.build().map_err(|e| e.to_string())
}

fn touches(check: &Check, files: &[String]) -> bool {
    if check.paths.is_empty() {
        return true;
    }
    match patterns(&check.paths) {
        Ok(patterns) => files.iter().any(|file| {
            patterns
                .matched_path_or_any_parents(file, false)
                .is_ignore()
        }),
        Err(_) => true,
    }
}

pub fn normalize_checks(checks: Vec<Check>) -> Result<Vec<Check>, String> {
    if checks.len() > MAX_CHECKS {
        return Err(format!("a project has at most {MAX_CHECKS} checks"));
    }
    let mut out: Vec<Check> = Vec::with_capacity(checks.len());
    for check in checks {
        let check = Check {
            name: check.name.trim().to_owned(),
            command: check.command.trim().to_owned(),
            paths: check
                .paths
                .iter()
                .map(|path| path.trim().to_owned())
                .filter(|path| !path.is_empty())
                .collect(),
            heavy: check.heavy,
            devices: check.devices,
        };
        if check.name.is_empty() || check.command.is_empty() {
            return Err("every check has a name and a command".into());
        }
        if check.name.chars().count() > 80 || check.command.chars().count() > MAX_COMMAND_CHARS {
            return Err(format!(
                "a check's name has at most 80 characters and its command {MAX_COMMAND_CHARS}: put a longer one in a script"
            ));
        }
        if out.iter().any(|other| other.name == check.name) {
            return Err(format!("two checks are named {}", check.name));
        }
        patterns(&check.paths)?;
        out.push(check);
    }
    Ok(out)
}

async fn file_checks(dir: &Path, commit: &str) -> Result<Option<Vec<Check>>, String> {
    #[derive(Deserialize)]
    struct ProjectFile {
        #[serde(default)]
        checks: Option<Vec<Check>>,
    }
    let Ok(text) = git(dir, &["show", &format!("{commit}:{PROJECT_FILE}")]).await else {
        return Ok(None);
    };
    let file: ProjectFile =
        serde_json::from_str(&text).map_err(|e| format!("invalid {PROJECT_FILE}: {e}"))?;
    let checks = file.checks.map(normalize_checks).transpose()?;
    if let Some(check) = checks.iter().flatten().find(|c| !c.devices.is_empty()) {
        return Err(format!(
            "{PROJECT_FILE} names `devices` for {}: everyone on the project shares that file, and devices are each person's own. Take them out of it and pass them in ask_checks",
            check.name
        ));
    }
    Ok(checks)
}

/// The file never names devices: two lists that differ only there are the same.
fn without_devices(checks: &[Check]) -> Vec<Check> {
    checks
        .iter()
        .map(|check| Check {
            devices: Vec::new(),
            ..check.clone()
        })
        .collect()
}

fn tail(log: &str) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(log)?;
        let from = file.metadata()?.len().saturating_sub(LOG_TAIL as u64);
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    };
    read().unwrap_or_default()
}

fn took(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

impl MergeQueue {
    pub fn open(
        profile_store_root: &Path,
        here: Place,
        devices: watch::Receiver<Vec<Device>>,
    ) -> Result<Self, EngineError> {
        std::fs::create_dir_all(profile_store_root)?;
        let path = profile_store_root.join(STORE_FILE);
        let mut state = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<QueueFile>(&bytes) {
                Ok(file) if file.version == STORE_VERSION => file,
                Ok(_) | Err(_) => {
                    // Set aside, not overwritten: it holds what the person allowed.
                    let aside = path.with_extension("json.unreadable");
                    let _ = std::fs::rename(&path, &aside);
                    tracing::warn!(path = %aside.display(), "unreadable merge queue; starting empty");
                    empty_file()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => empty_file(),
            Err(err) => return Err(err.into()),
        };
        for project in state.projects.values_mut() {
            project.here = here.id.clone();
        }
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                logs: profile_store_root.join("merge-queue"),
                state: Mutex::new(state),
                gate: tokio::sync::Mutex::new(()),
                here,
                devices,
                call: Mutex::default(),
                pace: Mutex::default(),
                heavy: Mutex::default(),
                freed: Arc::default(),
                lanes: Mutex::default(),
                stray: Arc::default(),
                sweeping: std::sync::Once::new(),
                running: Mutex::default(),
                changed: watch::channel(0).0,
                waits: watch::channel(Vec::new()).0,
                following: std::sync::Once::new(),
            }),
        })
    }

    fn project(&self, space: &str) -> Result<Project, String> {
        lock(&self.inner.state)
            .projects
            .get(space)
            .cloned()
            .ok_or_else(|| {
                "this project has no merge queue yet: the chat the person picks to run it calls `manage`".to_owned()
            })
    }

    fn update<R>(
        &self,
        space: &str,
        change: impl FnOnce(&mut Project) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut state = lock(&self.inner.state);
        let mut next = state.clone();
        let project = next
            .projects
            .get_mut(space)
            .ok_or("this project has no merge queue")?;
        let out = change(project)?;
        if next != *state {
            persist_json(&self.inner.path, &next).map_err(|e| e.to_string())?;
            *state = next;
            self.inner.changed.send_modify(|n| *n += 1);
        }
        Ok(out)
    }

    /// Ticks whenever anything a page shows may have changed.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.changed.subscribe()
    }

    /// The projects whose queue waits for the person, kept up to date from
    /// the first call on by one task: nothing runs while no queue changes.
    pub fn waits(&self) -> watch::Receiver<Vec<String>> {
        let out = self.inner.waits.subscribe();
        self.inner.following.call_once(|| {
            let inner = Arc::downgrade(&self.inner);
            let mut changes = self.inner.changed.subscribe();
            tokio::spawn(async move {
                loop {
                    let Some(queue) = inner.upgrade().map(|inner| MergeQueue { inner }) else {
                        return;
                    };
                    let _ = changes.borrow_and_update();
                    let projects = lock(&queue.inner.state).projects.clone();
                    let mut now = Vec::new();
                    for (space, project) in &projects {
                        if waits_for_person(project).await {
                            now.push(space.clone());
                        }
                    }
                    queue.inner.waits.send_if_modified(|was| {
                        let differs = *was != now;
                        *was = now;
                        differs
                    });
                    drop(queue);
                    if changes.changed().await.is_err() {
                        return;
                    }
                }
            });
        });
        out
    }

    pub fn has(&self, space: &str) -> bool {
        lock(&self.inner.state).projects.contains_key(space)
    }

    pub fn running(&self, space: &str) -> bool {
        lock(&self.inner.state)
            .projects
            .get(space)
            .is_some_and(|project| project.run.is_some())
    }

    /// Whether a check prints now: its log grows without the store changing.
    pub fn printing(&self, space: &str) -> bool {
        lock(&self.inner.state)
            .projects
            .get(space)
            .and_then(|project| project.run.as_ref())
            .is_some_and(|run| run.now.is_some())
    }

    /// The project's queue, made on first use. `target` changes the branch it merges into.
    pub async fn ensure(
        &self,
        space: &str,
        root: &Path,
        home: &Path,
        target: Option<&str>,
    ) -> Result<(), String> {
        if home.starts_with(root) {
            return Err(
                "the merge queue's worktrees would sit inside the project: choose another worktree location in Settings".into(),
            );
        }
        if let Some(target) = target {
            rev(root, &format!("refs/heads/{target}")).await?;
        }
        let known = lock(&self.inner.state)
            .projects
            .get(space)
            .map(|project| project.root.clone());
        match known {
            Some(known) if known == root => {}
            Some(known) => {
                return Err(format!(
                    "this project's merge queue was made for {}, and the project is now at {}",
                    known.display(),
                    root.display()
                ));
            }
            None => {
                let target = match target {
                    Some(target) => target.to_owned(),
                    None => default_target(root).await?,
                };
                let mut state = lock(&self.inner.state);
                let mut next = state.clone();
                next.projects
                    .entry(space.to_owned())
                    .or_insert_with(|| Project {
                        root: root.to_owned(),
                        home: home.to_owned(),
                        target,
                        manager: None,
                        checks: None,
                        last_id: 0,
                        entries: Vec::new(),
                        batch: None,
                        run: None,
                        results: Vec::new(),
                        waived: Vec::new(),
                        asks: Vec::new(),
                        landed: Vec::new(),
                        strays: Vec::new(),
                        ready: BTreeMap::new(),
                        here: self.inner.here.id.clone(),
                    });
                persist_json(&self.inner.path, &next).map_err(|e| e.to_string())?;
                *state = next;
                self.inner.changed.send_modify(|n| *n += 1);
                return Ok(());
            }
        }
        if let Some(target) = target {
            self.update(space, |project| {
                if project.target != target {
                    project.target = target.to_owned();
                    project.batch = None;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn manager(&self, space: &str) -> Option<String> {
        lock(&self.inner.state).projects.get(space)?.manager.clone()
    }

    pub fn set_manager(&self, space: &str, chat: Option<&str>) -> Result<(), String> {
        self.update(space, |project| {
            project.manager = chat.map(str::to_owned);
            Ok(())
        })
    }

    pub async fn submit(&self, space: &str, new: Submission) -> Result<Entry, String> {
        let project = self.project(space)?;
        if new.branch == project.target {
            return Err(format!(
                "{} is the branch the queue merges into: hand in a branch of its own",
                project.target
            ));
        }
        let commit = rev(
            &project.root,
            &format!("refs/heads/{}^{{commit}}", new.branch),
        )
        .await
        .map_err(|_| format!("no branch {} in this project", new.branch))?;
        let target = format!("refs/heads/{}", project.target);
        if is_ancestor(&project.root, &commit, &target).await {
            return Err(format!(
                "{} has nothing that {} does not already have: commit your work on it first",
                new.branch, project.target
            ));
        }
        let (added, removed) = numstat(&project.root, &format!("{target}...{commit}")).await;
        let copies = self.keep_pictures(space, &commit, &new.shown)?;
        let done = self.update(space, |project| {
            let waiting = project
                .entries
                .iter()
                .position(|e| e.branch == new.branch && e.state == EntryState::Waiting);
            let id = match waiting {
                Some(at) => project.entries[at].id.clone(),
                None => {
                    project.last_id += 1;
                    format!("m{}", project.last_id)
                }
            };
            let same = waiting
                .map(|at| &project.entries[at])
                .filter(|old| old.commit == commit);
            let approved_at = same.and_then(|old| old.approved_at);
            // A new commit shows something else: its old pictures are not its own.
            let mut pictures = same.map(|old| old.pictures.clone()).unwrap_or_default();
            let mut gone: Vec<Picture> = waiting
                .map(|at| &project.entries[at])
                .filter(|old| old.commit != commit)
                .map(|old| old.pictures.clone())
                .unwrap_or_default();
            gone.extend(put(&mut pictures, copies.clone()));
            let undone = project
                .entries
                .iter()
                .rfind(|e| e.branch == new.branch)
                .is_some_and(|e| e.undone && !matches!(e.state, EntryState::Merged { .. }));
            let entry = Entry {
                id,
                branch: new.branch,
                commit,
                chat: new.chat,
                asked: new.asked,
                visible: new.visible || waiting.is_some_and(|at| project.entries[at].visible),
                undone,
                note: new.note,
                at: now_ms(),
                state: EntryState::Waiting,
                approved_at,
                added,
                removed,
                pictures,
            };
            match waiting {
                Some(at) => project.entries[at] = entry.clone(),
                None => project.entries.push(entry.clone()),
            }
            let settled = project
                .entries
                .iter()
                .filter(|e| e.state != EntryState::Waiting)
                .count();
            let mut drop = settled.saturating_sub(KEPT_ENTRIES);
            project.entries.retain(|e| {
                let goes = drop > 0 && e.state != EntryState::Waiting;
                drop -= usize::from(goes);
                if goes {
                    gone.extend(e.pictures.iter().cloned());
                }
                !goes
            });
            Ok((entry, gone))
        });
        settle(done, copies)
    }

    /// Copies what an agent hands in, so the pictures outlive its worktree.
    fn keep_pictures(
        &self,
        space: &str,
        commit: &str,
        shown: &Shown,
    ) -> Result<Vec<Picture>, String> {
        let mut out = Vec::new();
        for (kind, path) in [
            (PictureKind::Before, &shown.before),
            (PictureKind::After, &shown.after),
        ] {
            let Some(path) = path else { continue };
            let word = match kind {
                PictureKind::Before => "before",
                PictureKind::After => "after",
            };
            let kept = read_picture(path, word).and_then(|(bytes, ext, w, h)| {
                let dir = self.inner.logs.join(space).join("pictures");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                // A fresh name each time: the page caches a picture by its path.
                let to = dir.join(format!(
                    "{}-{word}-{}.{ext}",
                    short(commit),
                    crate::new_id()
                ));
                std::fs::write(&to, bytes).map_err(|e| e.to_string())?;
                Ok(Picture {
                    kind,
                    path: to.to_string_lossy().into_owned(),
                    w,
                    h,
                    commit: commit.to_owned(),
                })
            });
            match kept {
                Ok(picture) => out.push(picture),
                Err(error) => {
                    forget(out);
                    return Err(error);
                }
            }
        }
        Ok(out)
    }

    /// The managing chat adds or replaces a waiting branch's pictures.
    pub fn show(&self, space: &str, id: &str, shown: &Shown) -> Result<Entry, String> {
        if shown.is_empty() {
            return Err("name a `before` or an `after` picture, or both".into());
        }
        let project = self.project(space)?;
        let commit = project
            .entry(id)
            .filter(|entry| entry.state == EntryState::Waiting)
            .map(|entry| entry.commit.clone())
            .ok_or_else(|| format!("{id} is not a waiting entry"))?;
        let copies = self.keep_pictures(space, &commit, shown)?;
        let done = self.update(space, |project| {
            let entry = project
                .entries
                .iter_mut()
                .find(|entry| entry.id == id && entry.state == EntryState::Waiting && entry.commit == commit)
                .ok_or_else(|| format!("{id} was handed in again meanwhile: look at its new commit, then send its pictures again"))?;
            let gone = put(&mut entry.pictures, copies.clone());
            Ok((entry.clone(), gone))
        });
        settle(done, copies)
    }

    /// Takes a waiting branch out, for its owner or the manager.
    pub fn give_back(
        &self,
        space: &str,
        id: &str,
        by: &str,
        reason: &str,
    ) -> Result<Entry, String> {
        self.update(space, |project| {
            let manages = project.manager.as_deref() == Some(by);
            let entry = project
                .entries
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or_else(|| format!("no entry {id}"))?;
            if entry.chat != by && !manages {
                return Err(
                    "only the managing chat, or the chat that handed a branch in, takes it out"
                        .into(),
                );
            }
            if entry.state != EntryState::Waiting {
                return Err(format!("{} is no longer waiting", entry.branch));
            }
            entry.state = EntryState::Returned {
                reason: reason.to_owned(),
                by_person: false,
                at: now_ms(),
            };
            Ok(entry.clone())
        })
    }

    /// The manager may find that a change shows after all; it can never say the opposite.
    pub fn mark_visible(&self, space: &str, id: &str) -> Result<(), String> {
        self.update(space, |project| {
            let entry = project
                .entries
                .iter_mut()
                .find(|entry| entry.id == id && entry.state == EntryState::Waiting)
                .ok_or_else(|| format!("no waiting entry {id}"))?;
            entry.visible = true;
            Ok(())
        })
    }

    /// Puts the waiting branches (or `ids`) together. The same batch goes on
    /// where it stood; one that lost a branch starts again from the target.
    pub async fn compose(&self, space: &str, ids: Option<Vec<String>>) -> Result<Value, String> {
        let _gate = self.inner.gate.lock().await;
        let project = self.project(space)?;
        let waiting = |entry: &&Entry| entry.state == EntryState::Waiting;
        let wanted: Vec<Entry> = match &ids {
            None => project.entries.iter().filter(waiting).cloned().collect(),
            Some(ids) => {
                if let Some(id) = ids
                    .iter()
                    .find(|id| project.entry(id).filter(waiting).is_none())
                {
                    return Err(format!("{id} is not a waiting entry"));
                }
                project
                    .entries
                    .iter()
                    .filter(|entry| ids.contains(&entry.id))
                    .cloned()
                    .collect()
            }
        };
        if wanted.is_empty() {
            return Err("no branch is waiting".into());
        }
        let root = &project.root;
        let dir = project.batch_dir();
        let target = rev(root, &format!("refs/heads/{}", project.target)).await?;
        let mut before = project
            .batch
            .clone()
            .filter(|batch| {
                batch
                    .entries
                    .iter()
                    .all(|id| wanted.iter().any(|entry| entry.id == *id))
            })
            .filter(|_| dir.exists());
        // Built on a target that has since gone back (an undo, a reset by hand): it would bring that code back.
        if let Some(batch) = &before
            && !is_ancestor(root, &batch.base, &target).await
        {
            before = None;
        }
        let mut dropped = Vec::new();
        if dir.exists() {
            own_worktree(root, &dir).await?;
            if merging(&dir).await {
                if before.is_some() {
                    return Err(format!(
                        "a merge is still open in {}: resolve its conflicts there, git add and git commit, then call batch again. To leave that branch out instead, `return` it",
                        dir.display()
                    ));
                }
            } else {
                if !git(&dir, &["status", "--porcelain", "--untracked-files=no"])
                    .await?
                    .is_empty()
                {
                    return Err(format!(
                        "{} has uncommitted changes: commit your fix there first, or discard it",
                        dir.display()
                    ));
                }
                if before.is_none() && project.batch.is_some() {
                    dropped = self.fixes(&project, &dir, "HEAD").await;
                }
            }
        }
        if before.is_none() {
            check_out(root, &dir, &target, false).await?;
        }
        let entries = before.take().map(|batch| batch.entries).unwrap_or_default();
        self.update(space, |project| {
            project.batch = Some(Batch {
                base: target.clone(),
                entries,
            });
            Ok(())
        })?;
        let mut conflict = None;
        if !is_ancestor(&dir, &target, "HEAD").await {
            let message = format!("Merge branch '{}' into the batch", project.target);
            conflict = merge_in(&dir, &target, &message)
                .await?
                .map(|files| json!({ "branch": project.target, "files": files }));
        }
        for entry in &wanted {
            if conflict.is_some() {
                break;
            }
            self.update(space, |project| {
                if let Some(batch) = &mut project.batch
                    && !batch.entries.contains(&entry.id)
                {
                    batch.entries.push(entry.id.clone());
                }
                Ok(())
            })?;
            if is_ancestor(&dir, &entry.commit, "HEAD").await {
                continue;
            }
            let message = format!("Merge branch '{}'", entry.branch);
            conflict = merge_in(&dir, &entry.commit, &message)
                .await?
                .map(|files| json!({ "id": entry.id, "branch": entry.branch, "files": files }));
        }
        let mut out = self.view(space).await?;
        if let Some(conflict) = conflict {
            out["conflict"] = conflict;
        }
        if !dropped.is_empty() {
            out["leftOut"] = json!(dropped);
        }
        Ok(out)
    }

    async fn fixes(&self, project: &Project, dir: &Path, head: &str) -> Vec<String> {
        let Some(batch) = &project.batch else {
            return Vec::new();
        };
        let mut args = vec![
            "log",
            "--no-merges",
            "--format=%h %s",
            head,
            "--not",
            &batch.base,
        ];
        args.extend(
            batch
                .entries
                .iter()
                .filter_map(|id| project.entry(id))
                .map(|entry| entry.commit.as_str()),
        );
        let log = git(dir, &args).await.unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }

    async fn standing(
        &self,
        project: &Project,
        dir: &Path,
        check: &Check,
        head: &str,
        tree: &str,
    ) -> Standing {
        let waived = project
            .waived
            .iter()
            .any(|waiver| waiver.tree == tree && waiver.name == check.name);
        match project.latest(check, tree) {
            Some(result) if result.passed => return Standing::Passed,
            _ if waived => return Standing::Waived,
            Some(result) => {
                return Standing::Failed {
                    log: result.log.clone(),
                };
            }
            None => {}
        }
        // A check that names its paths speaks for any code that leaves them alone.
        if !check.paths.is_empty() {
            let mut seen = Vec::new();
            for result in project
                .results
                .iter()
                .rev()
                .filter(|result| result.passed && project.counts(result, check))
            {
                if seen.contains(&&result.tree) {
                    continue;
                }
                seen.push(&result.tree);
                if seen.len() > 5 {
                    break;
                }
                if changed(dir, &result.commit, head)
                    .await
                    .is_ok_and(|files| !touches(check, &files))
                {
                    return Standing::Passed;
                }
            }
        }
        Standing::Missing
    }

    async fn needed(
        &self,
        project: &Project,
        head: &str,
    ) -> Result<Vec<(Check, Standing)>, String> {
        let Some(batch) = &project.batch else {
            return Ok(Vec::new());
        };
        let dir = project.batch_dir();
        let tree = rev(&dir, &format!("{head}^{{tree}}")).await?;
        let files = changed(&dir, &batch.base, head).await?;
        let mut out = Vec::new();
        for check in project.checks.iter().flatten() {
            if touches(check, &files) {
                let standing = self.standing(project, &dir, check, head, &tree).await;
                out.push((check.clone(), standing));
            }
        }
        Ok(out)
    }

    /// Everything that still keeps the batch from landing, in the order to clear it.
    /// It judges `head` and nothing else: the manager can commit in the worktree meanwhile.
    async fn blockers(&self, project: &Project, head: &str) -> Result<Vec<String>, String> {
        let Some(batch) = &project.batch else {
            return Ok(vec!["there is no batch: call batch".into()]);
        };
        let dir = project.batch_dir();
        if merging(&dir).await {
            return Ok(vec![format!(
                "a merge is open in {}: resolve and commit it, then call batch again",
                dir.display()
            )]);
        }
        let mut out = Vec::new();
        if !git(&dir, &["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty()
        {
            out.push(format!(
                "commit or discard the changes in {}",
                dir.display()
            ));
        }
        let target = rev(&dir, &format!("refs/heads/{}", project.target)).await?;
        let mut stale = false;
        if !is_ancestor(&dir, &target, head).await || batch.base != target {
            stale = true;
            out.push(format!(
                "{} moved on: call batch to take it in; checks whose paths it left alone stay valid",
                project.target
            ));
        }
        let mut unseen = Vec::new();
        for id in &batch.entries {
            match project.entry(id) {
                Some(entry) if entry.state == EntryState::Waiting => {
                    if !is_ancestor(&dir, &entry.commit, head).await {
                        stale = true;
                        out.push(format!(
                            "{} was handed in again at {}: call batch",
                            entry.branch,
                            short(&entry.commit)
                        ));
                    }
                    if entry.needs_yes() {
                        unseen.push(format!("{} ({})", entry.branch, entry.id));
                    }
                }
                _ => {
                    stale = true;
                    out.push(format!("{id} is no longer waiting: call batch without it"));
                }
            }
        }
        if stale {
            return Ok(out);
        }
        match &project.checks {
            None => out
                .push("the person has allowed no checks yet: propose them with ask_checks".into()),
            Some(allowed) => {
                if file_checks(&dir, head)
                    .await?
                    .is_some_and(|checks| checks != without_devices(allowed))
                {
                    out.push(format!(
                        "this batch's {PROJECT_FILE} has other checks than the person allowed: call ask_checks"
                    ));
                }
                for (check, standing) in self.needed(project, head).await? {
                    match standing {
                        Standing::Passed | Standing::Waived => {}
                        Standing::Missing => out.push(format!(
                            "{} has not passed on this code: call check",
                            check.name
                        )),
                        Standing::Failed { log } => {
                            out.push(format!("{} fails on this code, log {log}", check.name))
                        }
                    }
                }
            }
        }
        if !unseen.is_empty() {
            out.push(format!(
                "the person has not approved {}: show them the change, then call ask_merge. To land the others meanwhile, call batch without it",
                unseen.join(", ")
            ));
        }
        Ok(out)
    }

    pub async fn view(&self, space: &str) -> Result<Value, String> {
        let project = self.project(space)?;
        let mut out = json!({
            "manager": project.manager,
            "mergesInto": project.target,
            "checks": project.checks,
            "waiting": project.entries.iter().filter(|e| e.state == EntryState::Waiting).collect::<Vec<_>>(),
            "recent": project.entries.iter().rev().filter(|e| e.state != EntryState::Waiting).take(10).collect::<Vec<_>>(),
        });
        if let Some(batch) = &project.batch {
            let dir = project.batch_dir();
            let head = rev(&dir, "HEAD").await;
            let blockers = match &head {
                Ok(head) => self.blockers(&project, head).await?,
                Err(_) => vec!["the batch's worktree is gone: call batch".into()],
            };
            let mut view = json!({
                "entries": batch.entries,
                "worktree": dir,
                "ready": blockers.is_empty(),
                "todo": blockers,
            });
            if let Ok(head) = head {
                if project.checks.is_some() {
                    let needed = self.needed(&project, &head).await?;
                    let tree = rev(&dir, &format!("{head}^{{tree}}")).await;
                    view["checks"] = needed
                        .iter()
                        .map(|(check, standing)| {
                            let is = match standing {
                                Standing::Passed => "passed",
                                Standing::Waived => "let through by the person",
                                Standing::Failed { .. } => "failed",
                                Standing::Missing => "not run",
                            };
                            let mut row = json!({ "name": check.name, "is": is });
                            if let Ok(tree) = &tree
                                && let Some(result) = project.latest(check, tree)
                                && let Some(device) = on_device(check, result.device.as_ref())
                            {
                                row["device"] = json!(device);
                            }
                            row
                        })
                        .collect();
                }
                view["commit"] = json!(head);
            }
            out["batch"] = view;
        }
        if let Some(run) = &project.run {
            out["running"] = json!({
                "commit": run.commit,
                "check": run.checks.get(run.done).map(|check| &check.name),
                "done": run.done,
                "of": run.checks.len(),
                "forMs": now_ms() - run.started_at,
            });
            match (&run.now, &run.wait) {
                (Some(now), _) => {
                    if let Some(check) = run.checks.get(run.done)
                        && let Some(device) = on_device(check, now.device.as_ref())
                    {
                        out["running"]["device"] = json!(device);
                    }
                }
                (None, Some(wait)) => out["running"]["waiting"] = json!(wait.words()),
                (None, None) => {}
            }
        }
        Ok(out)
    }

    /// Every check the batch at `head` is judged by, as the person's page shows it.
    async fn check_rows(&self, project: &Project, head: &str) -> Result<Vec<Value>, String> {
        let dir = project.batch_dir();
        let tree = rev(&dir, &format!("{head}^{{tree}}")).await?;
        let run = project.run.as_ref().filter(|run| run.commit == head);
        let on_target = |check: &Check| {
            let base = &project.batch.as_ref()?.base;
            project.on_target(check, project.latest(check, &tree)?, base)
        };
        let needed = self.needed(project, head).await?;
        let mut out = Vec::new();
        for check in project.checks.iter().flatten() {
            let Some((_, standing)) = needed.iter().find(|(c, _)| c == check) else {
                out.push(json!({ "name": check.name, "command": check.command, "paths": check.paths, "is": "skipped" }));
                continue;
            };
            let at = run.and_then(|run| {
                run.checks
                    .iter()
                    .position(|c| c == check)
                    .map(|at| (at, run))
            });
            let waits = |run: &Run| run.now.is_none() && run.wait.is_some();
            let is = match at {
                Some((at, run)) if at == run.done && waits(run) => "waiting",
                Some((at, run)) if at == run.done => "running",
                Some((at, run)) if at > run.done => "queued",
                _ => match standing {
                    Standing::Passed => "passed",
                    Standing::Waived => "waived",
                    Standing::Failed { .. } => "failed",
                    Standing::Missing => "notRun",
                },
            };
            let mut row = json!({ "name": check.name, "command": check.command, "paths": check.paths, "is": is });
            match (is, run.and_then(|run| run.now.as_ref())) {
                ("running", Some(now)) => {
                    row["startedAt"] = json!(now.started_at);
                    row["onTarget"] = json!(now.on_target);
                    row["log"] = json!(tail(&now.log));
                    row["device"] = json!(on_device(check, now.device.as_ref()));
                }
                ("waiting", _) => {
                    let wait = run.and_then(|run| run.wait.as_ref());
                    row["waiting"] = json!(wait.map(|wait| &wait.devices));
                    row["log"] = json!(wait.and_then(|wait| wait.log.as_deref()).map(tail));
                }
                ("running" | "queued", _) => {}
                _ => {
                    if let Some(result) = project.latest(check, &tree) {
                        row["durationMs"] = json!(result.duration_ms);
                        row["flaky"] = json!(result.flaky);
                        row["exitCode"] = json!(result.exit_code);
                        row["error"] = json!(result.error);
                        row["log"] = json!(tail(&result.log));
                        row["device"] = json!(on_device(check, result.device.as_ref()));
                    } else if is == "passed" {
                        row["reused"] = json!(true);
                    }
                    if is == "failed" || is == "waived" {
                        row["passesOnTarget"] = json!(on_target(check));
                    }
                }
            }
            out.push(row);
        }
        Ok(out)
    }

    /// The queue as the person's page shows it; null when the project has none.
    pub async fn page(&self, space: &str) -> Result<Value, String> {
        let Some(project) = lock(&self.inner.state).projects.get(space).cloned() else {
            return Ok(Value::Null);
        };
        let mut out = json!({
            "target": project.target,
            "manager": project.manager,
            "checks": project.checks,
            "entries": project.entries,
            "asks": project.asks,
            "landed": project.landed,
            "devices": self.named_devices(project.checks.iter().flatten().chain(
                project.asks.iter().flat_map(|ask| match &ask.kind {
                    AskKind::Checks { checks } => checks.as_slice(),
                    _ => &[],
                }),
            )),
            "batch": null,
            "running": null,
        });
        if let Some(batch) = &project.batch {
            let dir = project.batch_dir();
            let mut view = json!({ "base": batch.base, "entries": batch.entries, "worktree": dir });
            match rev(&dir, "HEAD").await {
                Ok(head) => {
                    let todo = self.blockers(&project, &head).await?;
                    view["ready"] = json!(todo.is_empty());
                    view["todo"] = json!(todo);
                    view["merging"] = json!(merging(&dir).await);
                    view["fixes"] = json!(self.fixes(&project, &dir, &head).await);
                    if project.checks.is_some() {
                        view["checks"] = json!(self.check_rows(&project, &head).await?);
                    }
                    view["commit"] = json!(head);
                }
                Err(_) => {
                    view["ready"] = json!(false);
                    view["todo"] = json!(["the batch's worktree is gone: call batch"]);
                }
            }
            out["batch"] = view;
        }
        if let Some(run) = &project.run {
            out["running"] = json!({
                "commit": run.commit,
                "check": run.checks.get(run.done).map(|check| &check.name),
                "done": run.done,
                "of": run.checks.len(),
                "startedAt": run.started_at,
            });
        }
        Ok(out)
    }

    /// One of this queue's open cards, by its request.
    pub fn ask(&self, space: &str, request_id: &str) -> Option<(String, AskKind)> {
        lock(&self.inner.state)
            .projects
            .get(space)?
            .asks
            .iter()
            .find(|ask| ask.request_id == request_id)
            .map(|ask| (ask.chat.clone(), ask.kind.clone()))
    }

    /// The person takes a waiting branch out, with what should change.
    pub fn send_back(&self, space: &str, id: &str, reason: &str) -> Result<Entry, String> {
        self.update(space, |project| {
            let entry = project
                .entries
                .iter_mut()
                .find(|entry| entry.id == id && entry.state == EntryState::Waiting)
                .ok_or_else(|| format!("{id} is no longer waiting"))?;
            entry.state = EntryState::Returned {
                reason: reason.to_owned(),
                by_person: true,
                at: now_ms(),
            };
            Ok(entry.clone())
        })
    }

    /// Puts the target back where the last batch found it, while nothing has
    /// landed on it since and it was not pushed; its branches wait again.
    pub async fn undo(&self, space: &str, commit: &str) -> Result<(String, Vec<Entry>), String> {
        let _gate = self.inner.gate.lock().await;
        let project = self.project(space)?;
        let last = project
            .landed
            .last()
            .filter(|landed| landed.commit == commit && !landed.undone)
            .ok_or("only the last merge can be undone, once")?;
        let branch = format!("refs/heads/{}", last.target);
        if rev(&project.root, &branch).await? != last.commit {
            return Err(format!(
                "not undone: {} has moved on since that merge, and nothing was changed",
                last.target
            ));
        }
        if let Ok(upstream) = rev(&project.root, &format!("{branch}@{{upstream}}")).await
            && is_ancestor(&project.root, &last.commit, &upstream).await
        {
            return Err(
                "not undone: that merge was pushed already, and nothing was changed".into(),
            );
        }
        let listing = git(&project.root, &["worktree", "list", "--porcelain"]).await?;
        let holder = parse_worktree_list(&listing)
            .into_iter()
            .find(|worktree| worktree.branch.as_deref() == Some(last.target.as_str()));
        match holder {
            // `--keep` refuses rather than touch a file with uncommitted changes.
            Some(holder) => {
                git(&holder.path, &["reset", "-q", "--keep", &last.base])
                    .await
                    .map_err(|error| {
                        format!(
                            "not undone, and nothing in {} was changed: {error}",
                            holder.path.display()
                        )
                    })?;
            }
            None => {
                git(
                    &project.root,
                    &["update-ref", &branch, &last.base, &last.commit],
                )
                .await?;
            }
        }
        let entries = self.update(space, |project| {
            let Some(last) = project.landed.last_mut() else {
                return Ok(Vec::new());
            };
            last.undone = true;
            let ids = last.entries.clone();
            let mut back = Vec::new();
            for id in &ids {
                let Some(merged) = project.entries.iter().position(|e| e.id == *id) else {
                    continue;
                };
                let branch = project.entries[merged].branch.clone();
                // Handed in again meanwhile: that entry waits, and carries the undo.
                let at = project
                    .entries
                    .iter()
                    .position(|e| e.branch == branch && e.state == EntryState::Waiting)
                    .unwrap_or(merged);
                let entry = &mut project.entries[at];
                entry.state = EntryState::Waiting;
                entry.approved_at = None;
                entry.undone = true;
                back.push(entry.clone());
            }
            Ok(back)
        })?;
        Ok((project.target, entries))
    }

    pub async fn start_run(&self, space: &str, names: Option<Vec<String>>) -> Result<(), String> {
        let _gate = self.inner.gate.lock().await;
        let project = self.project(space)?;
        if project.run.is_some() {
            return Err("checks are already running: `stop` them first".into());
        }
        let Some(batch) = &project.batch else {
            return Err("there is no batch: call batch".into());
        };
        let Some(allowed) = &project.checks else {
            return Err(
                "the person has allowed no checks yet: propose them with ask_checks".into(),
            );
        };
        let dir = project.batch_dir();
        if merging(&dir).await
            || !git(&dir, &["status", "--porcelain", "--untracked-files=no"])
                .await?
                .is_empty()
        {
            return Err(format!(
                "a check runs on a commit: commit what is open in {} first",
                dir.display()
            ));
        }
        let head = rev(&dir, "HEAD").await?;
        let checks: Vec<Check> = match names {
            Some(names) => names
                .iter()
                .map(|name| {
                    allowed
                        .iter()
                        .find(|check| check.name == *name)
                        .cloned()
                        .ok_or_else(|| format!("no check named {name}"))
                })
                .collect::<Result<_, _>>()?,
            None => self
                .needed(&project, &head)
                .await?
                .into_iter()
                .filter(|(_, standing)| {
                    matches!(standing, Standing::Missing | Standing::Failed { .. })
                })
                .map(|(check, _)| check)
                .collect(),
        };
        if checks.is_empty() {
            return Err(
                "nothing to run: every check this batch needs has passed on this code".into(),
            );
        }
        let run = Run {
            tree: rev(&dir, &format!("{head}^{{tree}}")).await?,
            commit: head,
            base: batch.base.clone(),
            checks,
            done: 0,
            started_at: now_ms(),
            now: None,
            wait: None,
        };
        self.update(space, |project| {
            project.run = Some(run);
            Ok(())
        })
    }

    /// The projects whose checks a restart cut short.
    pub fn unfinished(&self) -> Vec<String> {
        lock(&self.inner.state)
            .projects
            .iter()
            .filter(|(_, project)| project.run.is_some())
            .map(|(space, _)| space.clone())
            .collect()
    }

    pub fn stop_run(&self, space: &str) -> Result<(), String> {
        if let Some(token) = lock(&self.inner.running).remove(space) {
            token.cancel();
        }
        self.update(space, |project| {
            let run = project.run.take().ok_or("no check is running")?;
            if let Some(Now {
                device: Some(device),
                remote: Some(command),
                ..
            }) = run.now
            {
                project.strays.push(Stray::new(device, command));
            }
            Ok(())
        })?;
        self.sweep();
        Ok(())
    }

    pub fn end_run(&self, space: &str) {
        lock(&self.inner.running).remove(space);
        let _ = self.update(space, |project| {
            // Stopped and started again meanwhile: that one is not over.
            project.run = project.run.take().filter(|run| run.done < run.checks.len());
            Ok(())
        });
    }

    /// Runs what is left of the project's run and says how it ended; `None`
    /// when it was stopped. The run stays recorded until [`Self::end_run`].
    pub async fn drive(
        &self,
        space: &str,
        commands: &Commands,
        setup: Option<String>,
        tell: Tell,
    ) -> Option<String> {
        let token = CancellationToken::new();
        lock(&self.inner.running).insert(space.to_owned(), token.clone());
        let work = async {
            let run = self.project(space).ok()?.run?.started_at;
            let job = Job {
                space,
                run,
                commands,
                setup: setup.as_deref(),
                tell: &tell,
            };
            loop {
                let project = self.project(space).ok()?;
                let run = project.run.as_ref()?;
                if run.done >= run.checks.len() {
                    return Some(report(&project, run));
                }
                self.finish_check(&job).await?;
            }
        };
        tokio::select! {
            said = work => said,
            () = token.cancelled() => None,
        }
    }

    fn record(&self, space: &str, result: CheckResult) {
        let old = self.update(space, |project| {
            project.results.push(result);
            let extra = project.results.len().saturating_sub(KEPT_RESULTS);
            Ok(project.results.drain(..extra).collect::<Vec<_>>())
        });
        for result in old.unwrap_or_default() {
            let _ = std::fs::remove_file(result.log);
        }
    }

    pub async fn land(&self, space: &str) -> Result<Landed, String> {
        let _gate = self.inner.gate.lock().await;
        let project = self.project(space)?;
        let batch = project
            .batch
            .as_ref()
            .ok_or("not merged: there is no batch, call batch")?;
        let dir = project.batch_dir();
        let head = rev(&dir, "HEAD").await?;
        let blockers = self.blockers(&project, &head).await?;
        if !blockers.is_empty() {
            return Err(format!("not merged:\n- {}", blockers.join("\n- ")));
        }
        let fixes = self.fixes(&project, &dir, &head).await;
        let checks = self.check_rows(&project, &head).await?;
        let branch = format!("refs/heads/{}", project.target);
        let listing = git(&project.root, &["worktree", "list", "--porcelain"]).await?;
        let holder = parse_worktree_list(&listing)
            .into_iter()
            .find(|worktree| worktree.branch.as_deref() == Some(project.target.as_str()));
        match holder {
            // Git itself refuses here when the merge would touch a file with uncommitted changes.
            Some(holder) => {
                git(
                    &holder.path,
                    &["-c", "merge.autostash=false", "merge", "--ff-only", &head],
                )
                .await
                .map_err(|error| {
                    format!(
                        "not merged, and nothing in {} was changed: {error}",
                        holder.path.display()
                    )
                })?;
            }
            None => {
                git(&project.root, &["update-ref", &branch, &head, &batch.base]).await?;
            }
        }
        if rev(&project.root, &branch).await? != head {
            return Err(format!(
                "{} did not move to {}",
                project.target,
                short(&head)
            ));
        }
        let entries = self.update(space, |project| {
            let ids = project
                .batch
                .take()
                .map(|batch| batch.entries)
                .unwrap_or_default();
            let mut landed = Vec::new();
            for entry in project.entries.iter_mut().filter(|e| ids.contains(&e.id)) {
                entry.state = EntryState::Merged {
                    commit: head.clone(),
                };
                landed.push(entry.clone());
            }
            project.waived.clear();
            project.landed.push(LandedBatch {
                commit: head.clone(),
                base: batch.base.clone(),
                target: project.target.clone(),
                entries: ids,
                fixes: fixes.clone(),
                checks,
                at: now_ms(),
                undone: false,
            });
            let extra = project.landed.len().saturating_sub(KEPT_LANDED);
            project.landed.drain(..extra);
            Ok(landed)
        })?;
        Ok(Landed {
            commit: head,
            target: project.target,
            entries,
            fixes,
        })
    }

    /// The checks a card should put to the person: `proposed`, or what the batch's
    /// `zeron.json` asks for. A check of the file keeps the devices it was allowed on,
    /// and a proposed one without a command changes only its own row of that list.
    pub async fn proposed_checks(
        &self,
        space: &str,
        proposed: Option<Vec<ProposedCheck>>,
    ) -> Result<Vec<Check>, String> {
        let project = self.project(space)?;
        let checks = match proposed {
            Some(all) if all.iter().all(|check| check.command.is_some()) => all
                .into_iter()
                .map(|check| check.over(None))
                .collect::<Result<_, _>>()?,
            proposed => {
                let (dir, commit) = match &project.batch {
                    Some(_) => (project.batch_dir(), "HEAD".to_owned()),
                    None => (
                        project.root.clone(),
                        format!("refs/heads/{}", project.target),
                    ),
                };
                let allowed = project.checks.unwrap_or_default();
                let mut checks = match file_checks(&dir, &commit).await? {
                    Some(checks) => checks,
                    None if proposed.is_some() => allowed.clone(),
                    None => {
                        return Err(format!(
                            "{PROJECT_FILE} has no checks: read the project and pass the ones you propose"
                        ));
                    }
                };
                for check in &mut checks {
                    if let Some(old) = allowed.iter().find(|old| old.name == check.name) {
                        check.devices = old.devices.clone();
                    }
                }
                for change in proposed.into_iter().flatten() {
                    let at = checks.iter().position(|check| check.name == change.name);
                    let check = change.over(at.map(|at| &checks[at]))?;
                    match at {
                        Some(at) => checks[at] = check,
                        None => checks.push(check),
                    }
                }
                checks
            }
        };
        let mut checks = normalize_checks(checks)?;
        for check in &mut checks {
            let mut ids: Vec<String> = Vec::new();
            for key in &check.devices {
                let id = self.named_device(key.trim())?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            check.devices = ids;
        }
        Ok(checks)
    }

    pub fn unapproved(&self, space: &str) -> Result<(String, Vec<Entry>), String> {
        let project = self.project(space)?;
        let entries = project
            .batch
            .iter()
            .flat_map(|batch| &batch.entries)
            .filter_map(|id| project.entry(id))
            .filter(|e| e.state == EntryState::Waiting && e.needs_yes())
            .cloned()
            .collect();
        Ok((project.target, entries))
    }

    /// A check the person may let through: red on the batch and on the target alike.
    pub async fn waivable(&self, space: &str, name: &str) -> Result<(String, AskKind), String> {
        let project = self.project(space)?;
        let batch = project.batch.as_ref().ok_or("there is no batch")?;
        let check = project
            .checks
            .iter()
            .flatten()
            .find(|check| check.name == name)
            .ok_or_else(|| format!("no check named {name}"))?;
        let dir = project.batch_dir();
        let tree = rev(&dir, "HEAD^{tree}").await?;
        let base = rev(&dir, &format!("{}^{{tree}}", batch.base)).await?;
        let both = project
            .latest(check, &tree)
            .filter(|result| !result.passed)
            .and_then(|result| project.ran(check, &base, project.device_of(result)))
            .is_some_and(|result| !result.passed);
        if !both {
            return Err(format!(
                "{name} is not red on both this batch and {}, so it is the batch's own fault: fix it or return the branch",
                project.target
            ));
        }
        Ok((
            project.target.clone(),
            AskKind::Waive {
                tree,
                name: name.to_owned(),
            },
        ))
    }

    pub fn expect_answer(
        &self,
        space: &str,
        chat: &str,
        request_id: &str,
        kind: AskKind,
    ) -> Result<(), String> {
        self.update(space, |project| {
            project.asks.push(Ask {
                chat: chat.to_owned(),
                request_id: request_id.to_owned(),
                kind,
            });
            let extra = project.asks.len().saturating_sub(KEPT_ASKS);
            project.asks.drain(..extra);
            Ok(())
        })
    }

    /// Records what the person said to one of this queue's cards, however long
    /// ago it was asked. Any other request passes by.
    pub fn answered(&self, chat: &str, request_id: &str, answers: &[UserInputAnswer]) {
        if answers.is_empty() {
            return;
        }
        let space = lock(&self.inner.state)
            .projects
            .iter()
            .find(|(_, project)| {
                project
                    .asks
                    .iter()
                    .any(|ask| ask.request_id == request_id && ask.chat == chat)
            })
            .map(|(space, _)| space.clone());
        let Some(space) = space else { return };
        let said = |id: &str, label: &str| {
            answers.iter().any(|answer| {
                answer.question_id.strip_prefix(ASK_ID) == Some(id)
                    && answer.labels.iter().any(|l| l == label)
            })
        };
        let recorded = self.update(&space, |project| {
            let Some(at) = project
                .asks
                .iter()
                .position(|ask| ask.request_id == request_id)
            else {
                return Ok(());
            };
            match project.asks.remove(at).kind {
                AskKind::Checks { checks } if said("checks", ALLOW) => {
                    // A check that waits for a device may get one from this yes.
                    for running in project.run.iter_mut().flat_map(|run| &mut run.checks) {
                        if let Some(check) = checks
                            .iter()
                            .find(|c| c.name == running.name && c.command == running.command)
                        {
                            running.devices = check.devices.clone();
                        }
                    }
                    project.checks = Some(checks)
                }
                AskKind::Waive { tree, name } if said("waive", LET_THROUGH) => {
                    project.waived.push(Waiver { tree, name });
                }
                AskKind::Merge { entries } => {
                    for (id, commit) in entries.iter().filter(|(id, _)| said(id, MERGE)) {
                        if let Some(entry) = project
                            .entries
                            .iter_mut()
                            .find(|entry| entry.id == *id && entry.commit == *commit)
                        {
                            entry.approved_at = Some(now_ms());
                        }
                    }
                }
                AskKind::Checks { .. } | AskKind::Waive { .. } => {}
            }
            Ok(())
        });
        if let Err(error) = recorded {
            tracing::warn!(%error, "merge queue: the person's answer was not kept");
        }
    }
}

/// Puts `new` in place of the pictures of the same kind; what it replaced goes.
fn put(pictures: &mut Vec<Picture>, new: Vec<Picture>) -> Vec<Picture> {
    let mut gone = Vec::new();
    for picture in new {
        if let Some(at) = pictures.iter().position(|p| p.kind == picture.kind) {
            gone.push(std::mem::replace(&mut pictures[at], picture));
        } else {
            pictures.push(picture);
        }
    }
    pictures.sort_by_key(|p| p.kind == PictureKind::After);
    gone
}

fn forget(pictures: impl IntoIterator<Item = Picture>) {
    for picture in pictures {
        let _ = std::fs::remove_file(picture.path);
    }
}

/// Removes the copies a refused change made, or the pictures a kept one let go.
fn settle(
    done: Result<(Entry, Vec<Picture>), String>,
    copies: Vec<Picture>,
) -> Result<Entry, String> {
    match done {
        Ok((entry, gone)) => {
            forget(gone);
            Ok(entry)
        }
        Err(error) => {
            forget(copies);
            Err(error)
        }
    }
}

/// Reads a picture an agent named, refusing what the Git page cannot show.
fn read_picture(path: &Path, what: &str) -> Result<(Vec<u8>, &'static str, u32, u32), String> {
    use std::io::Read;
    let at = path.display();
    let meta = std::fs::metadata(path).map_err(|_| {
        format!("{what}: nothing at {at}: give the full path of a picture file on this device")
    })?;
    if !meta.is_file() {
        return Err(format!(
            "{what}: {at} is not a file: give the path of a PNG, JPEG or WebP picture"
        ));
    }
    let too_big = || {
        format!(
            "{what}: {at} is over {} MB: send a smaller capture, a PNG screenshot or a JPEG",
            PICTURE_BYTES / (1024 * 1024)
        )
    };
    if meta.len() > PICTURE_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(PICTURE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{what}: {at} cannot be read: {e}"))?;
    if bytes.len() as u64 > PICTURE_BYTES {
        return Err(too_big());
    }
    let not_one = || {
        format!(
            "{what}: {at} is not a PNG, JPEG or WebP picture: send a screenshot in one of those"
        )
    };
    let format = image::guess_format(&bytes).map_err(|_| not_one())?;
    let ext = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::WebP => "webp",
        _ => return Err(not_one()),
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes));
    reader.set_format(format);
    let (w, h) = reader.into_dimensions().map_err(|_| not_one())?;
    if w == 0 || h == 0 || w > PICTURE_SIDE || h > PICTURE_SIDE {
        return Err(format!(
            "{what}: {at} is {w}x{h} pixels, and Zeron shows at most {PICTURE_SIDE} on a side: crop or scale it down"
        ));
    }
    Ok((bytes, ext, w, h))
}

/// Whether the project's queue waits for the person, as the Git page's own
/// "Waiting for you" says: checks to allow, a merge to approve, a check to let through.
async fn waits_for_person(project: &Project) -> bool {
    if project.checks.is_none() {
        return project
            .asks
            .iter()
            .any(|ask| matches!(ask.kind, AskKind::Checks { .. }));
    }
    if project.batch.is_none() || project.run.is_some() {
        return false;
    }
    let merge = project.asks.iter().any(|ask| match &ask.kind {
        AskKind::Merge { entries } => entries.iter().any(|(id, commit)| {
            project.entry(id).is_some_and(|entry| {
                entry.state == EntryState::Waiting
                    && entry.commit == *commit
                    && entry.approved_at.is_none()
            })
        }),
        _ => false,
    });
    if merge {
        return true;
    }
    let Some((tree, name)) = project.asks.iter().rev().find_map(|ask| match &ask.kind {
        AskKind::Waive { tree, name } => Some((tree, name)),
        _ => None,
    }) else {
        return false;
    };
    let Some(check) = project
        .checks
        .iter()
        .flatten()
        .find(|check| check.name == *name)
    else {
        return false;
    };
    let waived = project
        .waived
        .iter()
        .any(|waiver| waiver.tree == *tree && waiver.name == *name);
    if waived
        || !project
            .latest(check, tree)
            .is_some_and(|result| !result.passed)
    {
        return false;
    }
    rev(&project.batch_dir(), "HEAD^{tree}")
        .await
        .is_ok_and(|now| now == *tree)
}

/// The device's name, for a check that may run on more than this one.
fn on_device<'a>(check: &Check, device: Option<&'a Place>) -> Option<&'a str> {
    device
        .filter(|_| !check.devices.is_empty())
        .map(|device| device.name.as_str())
}

fn report(project: &Project, run: &Run) -> String {
    let mut text = format!(
        "Merge queue: the checks on batch {} ended.\n",
        short(&run.commit)
    );
    for check in &run.checks {
        let Some(result) = project.latest(check, &run.tree) else {
            continue;
        };
        let on = on_device(check, result.device.as_ref())
            .map(|name| format!(" on {name}"))
            .unwrap_or_default();
        if result.passed {
            text.push_str(&format!(
                "- {}: passed in {}{on}{}\n",
                check.name,
                took(result.duration_ms),
                if result.flaky {
                    " on its second run; the first failed, so it is flaky"
                } else {
                    ""
                }
            ));
            continue;
        }
        let why = match (&result.error, result.exit_code) {
            (Some(error), _) => error.clone(),
            (None, Some(code)) => format!("exit {code}"),
            (None, None) => "no exit code".into(),
        };
        let blame = match project.on_target(check, result, &run.base) {
            Some(true) => format!(
                "It passes on {} without this batch, so one of these branches broke it.",
                project.target
            ),
            Some(false) => format!(
                "It fails on {} too, so no branch here is to blame: the person decides with ask_waive.",
                project.target
            ),
            None => String::new(),
        };
        text.push_str(&format!(
            "- {}: failed twice{on} ({why}). {blame}\n  Log: {}\n  Its end:\n{}\n",
            check.name,
            result.log,
            tail(&result.log)
        ));
    }
    text
}

fn empty_file() -> QueueFile {
    QueueFile {
        version: STORE_VERSION,
        projects: BTreeMap::new(),
    }
}
