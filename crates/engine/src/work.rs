use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::chat_move::{self, UNATTENDED, WorkPackage, failed, git, is_sha};
use crate::repos::Repos;

pub const MAX_WORK_BYTES: u64 = 1 << 30;
pub const BRANCH_PREFIX: &str = "zeron/";

const ANCESTRY_RECENT: usize = 128;
const ANCESTRY_MAX: usize = 400;
const REMOTE_TIPS_MAX: usize = 100;
const CLONE_LIMIT: Duration = Duration::from_secs(15 * 60);
const CATCH_UP_LIMIT: Duration = Duration::from_secs(2 * 60);
const NEAR_ENOUGH: usize = 32;
const KEPT_PREFIX: &str = "refs/zeron/kept/";
const NEAR_REFS: &str = "refs/zeron/near-heads/";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Source {
    pub repository_id: String,
    pub name: String,
    pub remotes: Vec<String>,
    pub ancestry: Vec<String>,
    pub shallow: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Place {
    Main { previous: String },
    Worktree,
    Kept,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Landed {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_id: Option<String>,
    pub place: Place,
    /// A kept folder made by this very sync: the project's setup has not run in it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Back {
    pub branch: String,
    pub commit: String,
    pub base: String,
}

async fn common_dir(cwd: &Path) -> Result<PathBuf, EngineError> {
    Ok(PathBuf::from(
        git(
            cwd,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            &[],
        )
        .await?,
    ))
}

pub async fn main_checkout(cwd: &Path) -> Result<PathBuf, EngineError> {
    let common = common_dir(cwd).await?;
    Ok(match common.file_name() {
        Some(name) if name == ".git" => common.parent().unwrap_or(&common).to_path_buf(),
        _ => common,
    })
}

fn reaches_another_device(url: &str) -> bool {
    let url = url.trim();
    !url.starts_with("file:")
        && (url.contains("://")
            || url
                .split_once(':')
                .is_some_and(|(host, _)| host.contains('@')))
}

pub async fn describe(repos: &Repos, cwd: &Path) -> Result<Source, EngineError> {
    git(
        cwd,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        &[],
    )
    .await
    .map_err(|_| {
        failed("This folder is not a git repository with a commit, so there is no code to send.")
    })?;
    let main = main_checkout(cwd).await?;
    let name = main
        .file_name()
        .map(|name| name.to_string_lossy().trim_end_matches(".git").to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "project".to_string());
    let names = git(cwd, &["remote"], &[]).await.unwrap_or_default();
    let mut near: Vec<(u64, bool, String)> = Vec::new();
    for name in names.lines().map(str::trim).filter(|n| !n.is_empty()) {
        let Ok(url) = git(cwd, &["remote", "get-url", name], &[]).await else {
            continue;
        };
        if !reaches_another_device(&url) || near.iter().any(|(.., known)| *known == url) {
            continue;
        }
        // The receiver clones the first one: a fork's upstream can lack thousands of this HEAD's commits.
        let ahead = git(
            cwd,
            &[
                "rev-list",
                "--count",
                "HEAD",
                "--not",
                &format!("--remotes={name}"),
            ],
            &[],
        )
        .await
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(u64::MAX);
        near.push((ahead, name != "origin", url));
    }
    near.sort();
    let remotes = near.into_iter().map(|(.., url)| url).collect();
    let listed = git(
        cwd,
        &["rev-list", "--first-parent", "-n", "20000", "HEAD"],
        &[],
    )
    .await?;
    let mut ancestry = Vec::new();
    let mut step = 1usize;
    let mut next = ANCESTRY_RECENT;
    for (index, sha) in listed.lines().enumerate() {
        if ancestry.len() >= ANCESTRY_MAX {
            break;
        }
        if index < ANCESTRY_RECENT {
            ancestry.push(sha.to_string());
        } else if index == next {
            ancestry.push(sha.to_string());
            step *= 2;
            next += step;
        }
    }
    let tips = git(
        cwd,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(objectname)",
            "refs/remotes",
        ],
        &[],
    )
    .await
    .unwrap_or_default();
    for sha in tips.lines().take(REMOTE_TIPS_MAX) {
        if !ancestry.iter().any(|known| known == sha) {
            ancestry.push(sha.to_string());
        }
    }
    let shallow = tokio::fs::read_to_string(common_dir(cwd).await?.join("shallow"))
        .await
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|sha| is_sha(sha))
        .map(str::to_string)
        .collect();
    Ok(Source {
        repository_id: repos.repository_identity(&main).await?,
        name,
        remotes,
        ancestry,
        shallow,
        branch: git(cwd, &["symbolic-ref", "--short", "--quiet", "HEAD"], &[])
            .await
            .ok()
            .filter(|branch| !branch.is_empty()),
    })
}

// A bundle only builds on commits a ref reaches, so being present is not enough.
pub async fn known(repo: &Path, shas: &[String]) -> Vec<String> {
    let asked: Vec<&str> = shas
        .iter()
        .map(String::as_str)
        .filter(|sha| is_sha(sha))
        .collect();
    if asked.is_empty() {
        return Vec::new();
    }
    let mut present = vec!["rev-list", "--no-walk=unsorted", "--ignore-missing"];
    present.extend(&asked);
    let Ok(present) = git(repo, &present, &[]).await else {
        return Vec::new();
    };
    let present: Vec<&str> = present.lines().collect();
    if present.is_empty() {
        return Vec::new();
    }
    let mut loose = vec!["rev-list", "--no-walk=unsorted"];
    loose.extend(&present);
    loose.extend(["--not", "--all"]);
    let loose = git(repo, &loose, &[]).await.unwrap_or_default();
    present
        .into_iter()
        .filter(|sha| !loose.lines().any(|line| line == *sha))
        .map(str::to_string)
        .collect()
}

// A copy this device already had can be far behind the sender's history: what its nearest remote has need not cross the relay.
pub async fn haves_for(repo: &Path, source: &Source, catch_up: bool) -> Vec<String> {
    let mut haves = known(repo, &source.ancestry).await;
    let recent = &source.ancestry[..source.ancestry.len().min(NEAR_ENOUGH)];
    let near = |haves: &[String]| haves.iter().any(|have| recent.contains(have));
    if !catch_up || near(&haves) {
        return haves;
    }
    // One budget for all of them: an offer naming many slow remotes still answers before the sender stops waiting.
    let deadline = tokio::time::Instant::now() + CATCH_UP_LIMIT;
    // Every branch, not the remote's HEAD: the one that made it nearest may be another.
    let heads = format!("+refs/heads/*:{NEAR_REFS}*");
    for url in source.remotes.iter().filter(|url| fetchable(url)) {
        let args = ["fetch", "--quiet", "--no-tags", "--", url.as_str(), &heads];
        if matches!(
            tokio::time::timeout_at(deadline, git(repo, &args, &UNATTENDED)).await,
            Ok(Ok(_))
        ) {
            haves = known(repo, &source.ancestry).await;
            if near(&haves) {
                break;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    haves
}

/// The sender names the remotes; the receiver fetches only network ones, never a path on this device.
fn fetchable(url: &str) -> bool {
    !url.starts_with('-') && reaches_another_device(url)
}

fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '-' || c == '.').to_string();
    if cleaned.is_empty() {
        "project".to_string()
    } else {
        cleaned
    }
}

pub fn projects_root(data_dir: &Path) -> PathBuf {
    data_dir.join("projects")
}

pub fn kept_root(data_dir: &Path) -> PathBuf {
    data_dir.join("work")
}

pub async fn clone_project(
    data_dir: &Path,
    source: &Source,
) -> Result<(PathBuf, bool), EngineError> {
    let root = projects_root(data_dir);
    tokio::fs::create_dir_all(&root).await?;
    let base = folder_name(&source.name);
    let dir = (0..100)
        .map(|n| {
            if n == 0 {
                root.join(&base)
            } else {
                root.join(format!("{base}-{}", n + 1))
            }
        })
        .find(|dir| !dir.exists())
        .ok_or_else(|| failed("No free folder for this project on this device."))?;
    let target = dir.to_string_lossy().to_string();
    for url in source.remotes.iter().filter(|url| fetchable(url)) {
        let args = ["clone", "--quiet", "--", url.as_str(), target.as_str()];
        let cloned = matches!(
            tokio::time::timeout(CLONE_LIMIT, git(&root, &args, &UNATTENDED)).await,
            Ok(Ok(_))
        );
        if cloned && (source.ancestry.is_empty() || !known(&dir, &source.ancestry).await.is_empty())
        {
            return Ok((dir, true));
        }
        if dir.exists() {
            tokio::fs::remove_dir_all(&dir).await?;
        }
    }
    tokio::fs::create_dir_all(&dir).await?;
    let mut init = vec!["init", "--quiet"];
    if let Some(branch) = source.branch.as_deref().filter(|b| !b.starts_with('-')) {
        init.extend(["-b", branch]);
    }
    git(&dir, &init, &[]).await?;
    let shallow: Vec<&str> = source
        .shallow
        .iter()
        .map(String::as_str)
        .filter(|s| is_sha(s))
        .collect();
    if !shallow.is_empty() {
        tokio::fs::write(dir.join(".git").join("shallow"), shallow.join("\n") + "\n").await?;
    }
    Ok((dir, false))
}

async fn head_name(repo: &Path) -> String {
    match git(repo, &["symbolic-ref", "--short", "--quiet", "HEAD"], &[]).await {
        Ok(branch) if !branch.is_empty() => branch,
        _ => git(repo, &["rev-parse", "--verify", "--quiet", "HEAD"], &[])
            .await
            .unwrap_or_default(),
    }
}

async fn checked_out_elsewhere(repo: &Path, branch: &str) -> Result<bool, EngineError> {
    let head = format!("branch refs/heads/{branch}");
    let listing = git(repo, &["worktree", "list", "--porcelain"], &[]).await?;
    Ok(listing
        .split("\n\n")
        .skip(1)
        .any(|block| block.lines().any(|line| line == head)))
}

async fn borrow_main(
    repo: &Path,
    package: &WorkPackage,
    submodules: &[String],
) -> Result<Option<String>, EngineError> {
    let dirty = git(
        repo,
        &["status", "--porcelain", "--untracked-files=normal"],
        &[],
    )
    .await?;
    if !dirty.is_empty() || !chat_move::overlooked_files(repo, &[]).await?.is_empty() {
        return Ok(None);
    }
    let previous = head_name(repo).await;
    match &package.branch {
        Some(branch) => {
            let head = format!("refs/heads/{branch}");
            if let Ok(old) = git(repo, &["rev-parse", "--verify", "--quiet", &head], &[]).await {
                let forward = old == package.tip
                    || git(
                        repo,
                        &["merge-base", "--is-ancestor", &old, &package.tip],
                        &[],
                    )
                    .await
                    .is_ok();
                if !forward || checked_out_elsewhere(repo, branch).await? {
                    return Ok(None);
                }
            }
            git(
                repo,
                &["checkout", "--quiet", "-B", branch, &package.tip],
                &[],
            )
            .await?;
        }
        None => {
            git(
                repo,
                &["checkout", "--quiet", "--detach", &package.tip],
                &[],
            )
            .await?;
        }
    }
    if let Err(err) = chat_move::checkout_tree(repo, package, submodules).await {
        let _ = git(repo, &["reset", "--hard", "--quiet"], &[]).await;
        if !previous.is_empty() {
            let _ = git(repo, &["checkout", "--quiet", &previous], &[]).await;
        }
        return Err(err);
    }
    Ok(Some(previous))
}

pub async fn land_job(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
    busy: bool,
) -> Result<Landed, EngineError> {
    chat_move::validate(repo, package).await?;
    if !busy {
        let submodules = chat_move::receive(repos, repo, bundle, package).await?;
        let borrowed = borrow_main(repo, package, &submodules).await;
        let _ = git(repo, &["update-ref", "-d", &package.bundle_ref], &[]).await;
        if let Some(previous) = borrowed? {
            return Ok(Landed {
                path: repo.to_string_lossy().to_string(),
                branch: package.branch.clone(),
                checkout_id: repos.checkout_identity(repo).await.ok().map(|c| c.id),
                place: Place::Main { previous },
                created: false,
            });
        }
    }
    let landed = chat_move::apply(repos, repo, bundle, package).await?;
    Ok(Landed {
        path: landed.path,
        branch: Some(landed.branch),
        checkout_id: landed.checkout_id,
        place: Place::Worktree,
        created: false,
    })
}

pub async fn land_keep(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
    dir: &Path,
    key: &str,
) -> Result<Landed, EngineError> {
    chat_move::validate(repo, package).await?;
    let submodules = chat_move::receive(repos, repo, bundle, package).await?;
    let kept = format!("{KEPT_PREFIX}{key}");
    let created = !dir.join(".git").exists();
    let synced = async {
        if !created {
            git(
                dir,
                &[
                    "checkout",
                    "--force",
                    "--detach",
                    "--quiet",
                    &package.snapshot,
                ],
                &[],
            )
            .await?;
            git(dir, &["clean", "-fd", "--quiet"], &[]).await?;
        } else {
            if let Some(parent) = dir.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let _ = git(repo, &["worktree", "prune"], &[]).await;
            git(
                repo,
                &[
                    "worktree",
                    "add",
                    "--detach",
                    "--quiet",
                    &dir.to_string_lossy(),
                    &package.snapshot,
                ],
                &[],
            )
            .await?;
        }
        chat_move::checkout_submodules(dir, &submodules).await?;
        git(repo, &["update-ref", &kept, &package.snapshot], &[]).await
    }
    .await;
    let _ = git(repo, &["update-ref", "-d", &package.bundle_ref], &[]).await;
    synced?;
    Ok(Landed {
        path: dir.to_string_lossy().to_string(),
        branch: package.branch.clone(),
        checkout_id: repos.checkout_identity(dir).await.ok().map(|c| c.id),
        place: Place::Kept,
        created,
    })
}

pub async fn land_project(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
) -> Result<Landed, EngineError> {
    chat_move::validate(repo, package).await?;
    chat_move::receive(repos, repo, bundle, package).await?;
    let unborn = git(repo, &["rev-parse", "--verify", "--quiet", "HEAD"], &[])
        .await
        .is_err();
    let landed = async {
        if unborn {
            match &package.branch {
                Some(branch) => {
                    git(
                        repo,
                        &["checkout", "--quiet", "-B", branch, &package.tip],
                        &[],
                    )
                    .await?
                }
                None => {
                    git(
                        repo,
                        &["checkout", "--quiet", "--detach", &package.tip],
                        &[],
                    )
                    .await?
                }
            };
        }
        Ok::<_, EngineError>(())
    }
    .await;
    let _ = git(repo, &["update-ref", "-d", &package.bundle_ref], &[]).await;
    landed?;
    Ok(Landed {
        path: repo.to_string_lossy().to_string(),
        branch: package.branch.clone(),
        checkout_id: repos.checkout_identity(repo).await.ok().map(|c| c.id),
        place: Place::Project,
        created: false,
    })
}

pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "device".to_string()
    } else {
        slug
    }
}

pub fn back_branch(device: &str, branch: Option<&str>) -> String {
    let branch = branch
        .map(|branch| branch.strip_prefix(BRANCH_PREFIX).unwrap_or(branch))
        .filter(|branch| !branch.is_empty())
        .unwrap_or("work");
    format!("{BRANCH_PREFIX}{}/{branch}", slug(device))
}

pub async fn fetch_branch(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
    wanted: &str,
    replaces: Option<&str>,
) -> Result<Back, EngineError> {
    chat_move::validate(repo, package).await?;
    if wanted.starts_with('-')
        || git(repo, &["check-ref-format", "--branch", wanted], &[])
            .await
            .is_err()
    {
        return Err(failed(format!(
            "That branch name isn't valid here: {wanted}"
        )));
    }
    chat_move::receive(repos, repo, bundle, package).await?;
    let written = async {
        let tree = |commit: &str| {
            let spec = format!("{commit}^{{tree}}");
            async move { git(repo, &["rev-parse", &spec], &[]).await }
        };
        let commit = if tree(&package.snapshot).await? == tree(&package.tip).await? {
            package.tip.clone()
        } else {
            package.snapshot.clone()
        };
        for n in 0..50 {
            let name = if n == 0 {
                wanted.to_string()
            } else {
                format!("{wanted}-{}", n + 1)
            };
            let head = format!("refs/heads/{name}");
            match git(repo, &["rev-parse", "--verify", "--quiet", &head], &[]).await {
                Err(_) => {
                    git(repo, &["update-ref", &head, &commit, ""], &[]).await?;
                }
                Ok(old) if old == commit => {}
                Ok(old) => {
                    let listing = git(repo, &["worktree", "list", "--porcelain"], &[]).await?;
                    let in_use = listing
                        .lines()
                        .any(|line| line.strip_prefix("branch ") == Some(head.as_str()));
                    let forward = git(repo, &["merge-base", "--is-ancestor", &old, &commit], &[])
                        .await
                        .is_ok();
                    if in_use || !(forward || replaces == Some(old.as_str())) {
                        continue;
                    }
                    git(repo, &["update-ref", &head, &commit, &old], &[]).await?;
                }
            }
            return Ok(Back {
                branch: name,
                commit,
                base: package.tip.clone(),
            });
        }
        Err(failed("No free branch name for the work that came back."))
    }
    .await;
    let _ = git(repo, &["update-ref", "-d", &package.bundle_ref], &[]).await;
    written
}

pub async fn tree_of(cwd: &Path, scratch: &Path) -> Result<String, EngineError> {
    let tree = chat_move::files_tree(cwd, scratch, true).await;
    let _ = tokio::fs::remove_file(scratch).await;
    tree
}

pub async fn changed(cwd: &Path) -> Result<bool, EngineError> {
    Ok(!git(
        cwd,
        &["status", "--porcelain", "--untracked-files=normal"],
        &[],
    )
    .await?
    .is_empty())
}

/// Whether the folder holds exactly `tree`. A tree has only the commit each submodule is at, so
/// those are compared with their own.
async fn holds_only(cwd: &Path, tree: &str, scratch: &Path) -> Result<bool, EngineError> {
    let mut folders = vec![(cwd.to_path_buf(), tree.to_string())];
    while let Some((folder, tree)) = folders.pop() {
        if tree_of(&folder, scratch).await? != tree {
            return Ok(false);
        }
        for (path, commit) in chat_move::gitlinks(&folder, &tree).await? {
            let submodule = folder.join(path);
            if !submodule.join(".git").exists() {
                if std::fs::read_dir(&submodule).is_ok_and(|mut files| files.next().is_some()) {
                    return Ok(false);
                }
                continue;
            }
            if git(&submodule, &["rev-parse", "HEAD"], &[]).await? != commit {
                return Ok(false);
            }
            let spec = format!("{commit}^{{tree}}");
            folders.push((
                submodule.clone(),
                git(&submodule, &["rev-parse", &spec], &[]).await?,
            ));
        }
    }
    Ok(true)
}

pub async fn release(
    repos: &Repos,
    repo: &Path,
    path: &Path,
    place: &Place,
    fetched_tree: &str,
    scratch: &Path,
) -> Result<(), EngineError> {
    if matches!(place, Place::Kept | Place::Project) {
        return Ok(());
    }
    if !path.is_dir() {
        return Ok(());
    }
    if !holds_only(path, fetched_tree, scratch).await? {
        return Err(failed(
            "That folder changed after its work was fetched, so it stays as it is.",
        ));
    }
    match place {
        Place::Worktree => repos.delete_worktree(repo, path).await,
        Place::Main { previous } => {
            if previous.is_empty() {
                return Ok(());
            }
            git(path, &["checkout", "--force", "--quiet", previous], &[]).await?;
            git(path, &["clean", "-fd", "--quiet"], &[]).await?;
            Ok(())
        }
        Place::Kept | Place::Project => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub work_id: String,
    pub device_id: String,
    pub device: String,
    pub remote_cwd: String,
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub tip: String,
    pub snapshot: String,
    pub tree: String,
    pub place: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<Back>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_tree: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub repo: String,
    pub path: String,
    pub place: Place,
    pub from_device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packed_tree: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ledger {
    pub sent: BTreeMap<String, Sent>,
    pub jobs: BTreeMap<String, Job>,
    pub kept: BTreeMap<String, String>,
}

static LEDGER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ledger_path(data_dir: &Path) -> PathBuf {
    data_dir.join("work.json")
}

pub fn ledger(data_dir: &Path) -> Ledger {
    let _held = LEDGER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::fs::read(ledger_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn ledger_update<T>(
    data_dir: &Path,
    change: impl FnOnce(&mut Ledger) -> T,
) -> Result<T, EngineError> {
    let _held = LEDGER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = ledger_path(data_dir);
    let mut ledger: Ledger = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let out = change(&mut ledger);
    std::fs::create_dir_all(data_dir)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(&ledger).map_err(|e| failed(e.to_string()))?,
    )?;
    std::fs::rename(&tmp, &path)?;
    Ok(out)
}

fn switch_path(data_dir: &Path) -> PathBuf {
    data_dir.join("device-work.json")
}

pub fn accepts(data_dir: &Path) -> bool {
    std::fs::read(switch_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value["accept"].as_bool())
        .unwrap_or(true)
}

pub fn set_accepts(data_dir: &Path, accept: bool) -> Result<(), EngineError> {
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(
        switch_path(data_dir),
        serde_json::to_vec(&serde_json::json!({ "accept": accept }))
            .map_err(|e| failed(e.to_string()))?,
    )?;
    Ok(())
}

pub fn kept_key(from_device_id: &str, checkout: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(from_device_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(checkout.as_bytes());
    hasher
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_move::{IDENTITY, pack};

    async fn run(cwd: &Path, args: &[&str]) -> String {
        git(cwd, args, &IDENTITY)
            .await
            .unwrap_or_else(|err| panic!("git {args:?}: {err}"))
    }

    struct Rig {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        here: PathBuf,
        there: PathBuf,
        bundle: PathBuf,
        repos: Repos,
    }

    async fn rig() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let here = root.join("here");
        std::fs::create_dir_all(&here).unwrap();
        run(&here, &["init", "--quiet", "-b", "main"]).await;
        // (Git for Windows checks files out with CRLF unless told not to.)
        std::fs::write(here.join(".gitattributes"), "* -text\n").unwrap();
        std::fs::write(here.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(here.join("kept.txt"), "kept\n").unwrap();
        std::fs::write(here.join("edited.txt"), "before\n").unwrap();
        run(&here, &["add", "-A"]).await;
        run(&here, &["commit", "--quiet", "-m", "base"]).await;
        std::fs::write(here.join("second.txt"), "second\n").unwrap();
        run(&here, &["add", "-A"]).await;
        run(&here, &["commit", "--quiet", "-m", "second"]).await;
        run(
            &root,
            &["clone", "--quiet", &here.to_string_lossy(), "there"],
        )
        .await;
        let repos =
            Repos::with_worktrees_root(&root.join("data"), "device-there", root.join("worktrees"));
        Rig {
            there: root.join("there"),
            bundle: root.join("work.bundle"),
            here,
            repos,
            root,
            _tmp: tmp,
        }
    }

    async fn dirty_feature(here: &Path) -> String {
        run(here, &["switch", "--quiet", "-c", "feature"]).await;
        std::fs::write(here.join("committed.txt"), "unpushed\n").unwrap();
        run(here, &["add", "committed.txt"]).await;
        run(here, &["commit", "--quiet", "-m", "unpushed work"]).await;
        std::fs::write(here.join("edited.txt"), "after\n").unwrap();
        std::fs::write(here.join("new.txt"), "untracked\n").unwrap();
        run(here, &["rev-parse", "HEAD"]).await
    }

    async fn snapshot(cwd: &Path) -> (String, String) {
        (
            run(cwd, &["rev-parse", "HEAD"]).await,
            run(
                cwd,
                &["status", "--porcelain", "--branch", "--untracked-files=all"],
            )
            .await,
        )
    }

    #[tokio::test]
    async fn a_bundle_holds_only_what_the_receiver_lacks() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        let source = describe(&rig.repos, &rig.here).await.unwrap();
        assert_eq!(source.name, "here");
        assert_eq!(source.branch.as_deref(), Some("feature"));
        assert!(
            source.remotes.is_empty(),
            "a path on this device is no use to another"
        );

        let haves = known(&rig.there, &source.ancestry).await;
        assert_eq!(haves.len(), 2, "the two commits the clone has");
        let package = pack(
            &rig.here,
            &rig.bundle,
            "work-1",
            Some(&haves),
            MAX_WORK_BYTES,
        )
        .await
        .unwrap();
        let empty = rig.root.join("empty");
        run(&rig.root, &["init", "--quiet", "empty"]).await;
        let verify = ["bundle", "verify", "--quiet", &rig.bundle.to_string_lossy()];
        run(&rig.there, &verify).await;
        assert!(
            git(&empty, &verify, &[]).await.is_err(),
            "it builds on commits the receiver has"
        );

        let whole = rig.root.join("whole.bundle");
        let all = pack(&rig.here, &whole, "work-2", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        run(
            &empty,
            &["bundle", "verify", "--quiet", &whole.to_string_lossy()],
        )
        .await;
        assert!(package.bundle_bytes < all.bundle_bytes);
    }

    #[tokio::test]
    async fn an_unreachable_commit_is_not_offered_as_a_base() {
        let rig = rig().await;
        std::fs::write(rig.there.join("loose.txt"), "loose\n").unwrap();
        run(&rig.there, &["add", "-A"]).await;
        run(&rig.there, &["commit", "--quiet", "-m", "loose"]).await;
        let loose = run(&rig.there, &["rev-parse", "HEAD"]).await;
        run(&rig.there, &["reset", "--quiet", "--hard", "HEAD~1"]).await;
        run(&rig.there, &["reflog", "expire", "--expire=now", "--all"]).await;
        let tip = run(&rig.there, &["rev-parse", "HEAD"]).await;
        assert_eq!(
            known(&rig.there, &[loose, tip.clone(), "0".repeat(40)]).await,
            [tip]
        );
    }

    #[tokio::test]
    async fn a_job_borrows_a_clean_main_checkout_and_gives_it_back() {
        let rig = rig().await;
        let tip = dirty_feature(&rig.here).await;
        let before = snapshot(&rig.here).await;
        let haves = known(
            &rig.there,
            &describe(&rig.repos, &rig.here).await.unwrap().ancestry,
        )
        .await;
        let package = pack(
            &rig.here,
            &rig.bundle,
            "work-1",
            Some(&haves),
            MAX_WORK_BYTES,
        )
        .await
        .unwrap();
        assert_eq!(snapshot(&rig.here).await, before);

        let landed = land_job(&rig.repos, &rig.there, &rig.bundle, &package, false)
            .await
            .unwrap();
        assert_eq!(
            landed.place,
            Place::Main {
                previous: "main".into()
            }
        );
        assert_eq!(PathBuf::from(&landed.path), rig.there);
        assert_eq!(run(&rig.there, &["rev-parse", "HEAD"]).await, tip);
        assert_eq!(
            run(&rig.there, &["symbolic-ref", "--short", "HEAD"]).await,
            "feature"
        );
        assert_eq!(
            std::fs::read_to_string(rig.there.join("edited.txt")).unwrap(),
            "after\n"
        );
        assert_eq!(
            std::fs::read_to_string(rig.there.join("new.txt")).unwrap(),
            "untracked\n"
        );

        let scratch = rig.root.join("scratch.index");
        let fetched = tree_of(&rig.there, &scratch).await.unwrap();
        std::fs::write(rig.there.join("later.txt"), "after the fetch\n").unwrap();
        let refused = release(
            &rig.repos,
            &rig.there,
            &rig.there,
            &landed.place,
            &fetched,
            &scratch,
        )
        .await
        .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("changed after its work was fetched")
        );
        assert!(rig.there.join("later.txt").exists());
        std::fs::remove_file(rig.there.join("later.txt")).unwrap();
        release(
            &rig.repos,
            &rig.there,
            &rig.there,
            &landed.place,
            &fetched,
            &scratch,
        )
        .await
        .unwrap();
        assert_eq!(
            run(&rig.there, &["symbolic-ref", "--short", "HEAD"]).await,
            "main"
        );
        assert_eq!(run(&rig.there, &["status", "--porcelain"]).await, "");
        assert_eq!(run(&rig.there, &["rev-parse", "feature"]).await, tip);
    }

    #[tokio::test]
    async fn a_job_takes_a_worktree_when_the_main_checkout_is_dirty_or_in_use() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        let package = pack(&rig.here, &rig.bundle, "work-1", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        std::fs::write(rig.there.join("theirs.txt"), "local work\n").unwrap();
        let before = snapshot(&rig.there).await;
        let landed = land_job(&rig.repos, &rig.there, &rig.bundle, &package, false)
            .await
            .unwrap();
        assert_eq!(landed.place, Place::Worktree);
        assert_eq!(snapshot(&rig.there).await, before);
        std::fs::remove_file(rig.there.join("theirs.txt")).unwrap();

        let package = pack(&rig.here, &rig.bundle, "work-2", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        let busy = land_job(&rig.repos, &rig.there, &rig.bundle, &package, true)
            .await
            .unwrap();
        assert_eq!(busy.place, Place::Worktree);
        assert_eq!(
            run(&rig.there, &["symbolic-ref", "--short", "HEAD"]).await,
            "main"
        );

        let scratch = rig.root.join("scratch.index");
        let path = PathBuf::from(&busy.path);
        let fetched = tree_of(&path, &scratch).await.unwrap();
        release(
            &rig.repos,
            &rig.there,
            &path,
            &busy.place,
            &fetched,
            &scratch,
        )
        .await
        .unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_late_edit_that_git_overlooks_keeps_the_jobs_folder() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        let lib = rig.root.join("lib").to_string_lossy().to_string();
        let there = rig.there.to_string_lossy().to_string();
        run(&rig.root, &["clone", "--quiet", &there, &lib]).await;
        let scratch = rig.root.join("scratch.index");
        for (n, case) in [
            "assumed",
            "assumed, then deleted",
            "skipped",
            "outside the sparse rules",
            "in a submodule",
            "assumed in a submodule",
            "committed in an ignored submodule",
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("work-{n}");
            let package = pack(&rig.here, &rig.bundle, &id, Some(&[]), MAX_WORK_BYTES)
                .await
                .unwrap();
            let landed = land_job(&rig.repos, &rig.there, &rig.bundle, &package, true)
                .await
                .unwrap();
            let path = PathBuf::from(&landed.path);
            let mut folder = path.clone();
            if case.contains("submodule") {
                let allow = "protocol.file.allow=always";
                run(&path, &["-c", allow, "submodule", "add", &lib, "lib"]).await;
                if case.contains("ignored") {
                    let ignore = ["config", "-f", ".gitmodules", "submodule.lib.ignore", "all"];
                    run(&path, &ignore).await;
                    run(&path, &["add", ".gitmodules"]).await;
                }
                run(&path, &["commit", "--quiet", "-m", "lib"]).await;
                folder = path.join("lib");
            }
            let late = folder.join("second.txt");
            if case.starts_with("assumed") {
                run(
                    &folder,
                    &["update-index", "--assume-unchanged", "second.txt"],
                )
                .await;
            } else if case == "skipped" {
                run(&folder, &["update-index", "--skip-worktree", "second.txt"]).await;
            } else if case.contains("sparse") {
                run(&path, &["sparse-checkout", "set", "--no-cone", "/kept.txt"]).await;
                assert!(!late.exists());
            }
            let fetched = tree_of(&path, &scratch).await.unwrap();
            assert!(
                holds_only(&path, &fetched, &scratch).await.unwrap(),
                "{case}: nothing changed yet"
            );
            if case.contains("deleted") {
                std::fs::remove_file(&late).unwrap();
            } else {
                std::fs::write(&late, "later\n").unwrap();
            }
            if case.contains("committed") {
                run(&folder, &["commit", "--quiet", "-am", "later"]).await;
            }
            let place = &landed.place;
            let released = release(&rig.repos, &rig.there, &path, place, &fetched, &scratch).await;
            assert!(released.is_err(), "{case}: the edit was not seen");
            assert!(path.exists(), "{case}: the folder is gone");
        }
    }

    #[tokio::test]
    async fn a_main_checkout_with_an_overlooked_edit_is_not_borrowed() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        std::fs::write(rig.there.join("kept.txt"), "kept as it was\n").unwrap();
        run(
            &rig.there,
            &["update-index", "--assume-unchanged", "kept.txt"],
        )
        .await;
        let package = pack(&rig.here, &rig.bundle, "work-1", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        let landed = land_job(&rig.repos, &rig.there, &rig.bundle, &package, false)
            .await
            .unwrap();
        assert_eq!(landed.place, Place::Worktree);
    }

    #[tokio::test]
    async fn a_kept_folder_follows_each_sync_and_keeps_what_git_ignores() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        let dir = kept_root(&rig.root.join("data")).join("here-abc");
        let package = pack(&rig.here, &rig.bundle, "work-1", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        let landed = land_keep(&rig.repos, &rig.there, &rig.bundle, &package, &dir, "abc")
            .await
            .unwrap();
        assert_eq!(landed.place, Place::Kept);
        assert_eq!(
            std::fs::read_to_string(dir.join("edited.txt")).unwrap(),
            "after\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("new.txt")).unwrap(),
            "untracked\n"
        );
        assert!(!changed(&dir).await.unwrap());

        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::write(dir.join("build/out.o"), "object\n").unwrap();
        std::fs::write(dir.join("stray.txt"), "left by a command\n").unwrap();
        let untouched = std::fs::metadata(dir.join("kept.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert!(changed(&dir).await.unwrap());

        std::fs::write(rig.here.join("edited.txt"), "again\n").unwrap();
        std::fs::remove_file(rig.here.join("new.txt")).unwrap();
        let haves = known(
            &rig.there,
            &describe(&rig.repos, &rig.here).await.unwrap().ancestry,
        )
        .await;
        assert!(
            !haves.is_empty(),
            "the kept ref keeps the last sync reachable"
        );
        let package = pack(
            &rig.here,
            &rig.bundle,
            "work-2",
            Some(&haves),
            MAX_WORK_BYTES,
        )
        .await
        .unwrap();
        land_keep(&rig.repos, &rig.there, &rig.bundle, &package, &dir, "abc")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("edited.txt")).unwrap(),
            "again\n"
        );
        assert!(!dir.join("new.txt").exists());
        assert!(!dir.join("stray.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("build/out.o")).unwrap(),
            "object\n"
        );
        assert_eq!(
            std::fs::metadata(dir.join("kept.txt"))
                .unwrap()
                .modified()
                .unwrap(),
            untouched
        );
        assert_eq!(
            run(&rig.there, &["symbolic-ref", "--short", "HEAD"]).await,
            "main"
        );
    }

    #[tokio::test]
    async fn a_shallow_sender_fills_a_project_this_device_never_had() {
        let rig = rig().await;
        let shallow = rig.root.join("shallow");
        let url = format!("file://{}", rig.here.to_string_lossy());
        run(
            &rig.root,
            &["clone", "--quiet", "--depth", "1", &url, "shallow"],
        )
        .await;
        std::fs::write(shallow.join("fresh.txt"), "fresh\n").unwrap();
        run(&shallow, &["add", "-A"]).await;
        run(
            &shallow,
            &["commit", "--quiet", "-m", "on the shallow clone"],
        )
        .await;
        let tip = run(&shallow, &["rev-parse", "HEAD"]).await;
        let mut source = describe(&rig.repos, &shallow).await.unwrap();
        assert_eq!(source.shallow.len(), 1);
        assert!(
            source.remotes.is_empty(),
            "a file URL does not reach another device"
        );
        source.remotes = vec!["https://127.0.0.1:9/nowhere.git".into()];

        let data = rig.root.join("data");
        let (dir, cloned) = clone_project(&data, &source).await.unwrap();
        assert!(!cloned);
        assert_eq!(dir, projects_root(&data).join("shallow"));
        let package = pack(&shallow, &rig.bundle, "work-1", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        let landed = land_project(&rig.repos, &dir, &rig.bundle, &package)
            .await
            .unwrap();
        assert_eq!(landed.place, Place::Project);
        assert_eq!(run(&dir, &["rev-parse", "HEAD"]).await, tip);
        assert_eq!(
            run(&dir, &["symbolic-ref", "--short", "HEAD"]).await,
            "main"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("fresh.txt")).unwrap(),
            "fresh\n"
        );
        assert_eq!(run(&dir, &["status", "--porcelain"]).await, "");

        let (second, _) = clone_project(&data, &source).await.unwrap();
        assert_eq!(second, projects_root(&data).join("shallow-2"));
    }

    #[tokio::test]
    async fn a_receiver_builds_on_the_nearest_remote() {
        let rig = rig().await;
        let base = run(&rig.here, &["rev-parse", "HEAD~1"]).await;
        for step in 0..NEAR_ENOUGH {
            run(
                &rig.here,
                &[
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    &format!("step {step}"),
                ],
            )
            .await;
        }
        let near = run(&rig.here, &["rev-parse", "HEAD~1"]).await;
        for (name, tip) in [("origin", &base), ("fork", &near)] {
            let url = format!("https://{name}.invalid/project.git");
            run(&rig.here, &["remote", "add", name, &url]).await;
            run(
                &rig.here,
                &["update-ref", &format!("refs/remotes/{name}/main"), tip],
            )
            .await;
        }
        let mut source = describe(&rig.repos, &rig.here).await.unwrap();
        assert_eq!(
            source.remotes,
            [
                "https://fork.invalid/project.git",
                "https://origin.invalid/project.git"
            ],
            "the remote this HEAD is closest to comes first"
        );

        let head = run(&rig.here, &["rev-parse", "HEAD"]).await;
        assert!(!haves_for(&rig.there, &source, false).await.contains(&head));
        source.remotes = vec![format!("file://{}", rig.here.to_string_lossy())];
        assert!(
            !haves_for(&rig.there, &source, true).await.contains(&head),
            "a path on this device named by the sender is not fetched"
        );
        let here = format!("file://{}", rig.here.to_string_lossy());
        run(
            &rig.there,
            &["config", &format!("url.{here}.insteadOf"), "https://near.invalid/project.git"],
        )
        .await;
        source.remotes = vec!["https://near.invalid/project.git".into()];
        let haves = haves_for(&rig.there, &source, true).await;
        assert_eq!(
            haves.first(),
            Some(&head),
            "a copy far behind fetches the nearest remote before it answers"
        );
    }

    #[tokio::test]
    async fn work_comes_back_as_a_branch_and_this_checkout_is_not_touched() {
        let rig = rig().await;
        let tip = dirty_feature(&rig.here).await;
        let package = pack(&rig.here, &rig.bundle, "work-1", Some(&[]), MAX_WORK_BYTES)
            .await
            .unwrap();
        let landed = land_job(&rig.repos, &rig.there, &rig.bundle, &package, true)
            .await
            .unwrap();
        let job = PathBuf::from(&landed.path);
        std::fs::write(job.join("result.txt"), "done there\n").unwrap();
        run(&job, &["add", "result.txt"]).await;
        run(&job, &["commit", "--quiet", "-m", "result"]).await;
        std::fs::write(job.join("edited.txt"), "edited there\n").unwrap();
        let result = run(&job, &["rev-parse", "HEAD"]).await;

        let before = snapshot(&rig.here).await;
        let haves = known(
            &job,
            &describe(&rig.repos, &rig.here).await.unwrap().ancestry,
        )
        .await;
        assert_eq!(haves.first(), Some(&tip));
        let back = rig.root.join("back.bundle");
        let returned = pack(&job, &back, "work-2", Some(&haves), MAX_WORK_BYTES)
            .await
            .unwrap();
        let name = back_branch("Reina's PC", landed.branch.as_deref());
        assert_eq!(name, "zeron/reina-s-pc/feature");
        let fetched = fetch_branch(&rig.repos, &rig.here, &back, &returned, &name, None)
            .await
            .unwrap();
        assert_eq!(fetched.branch, name);
        assert_eq!(fetched.base, result);
        assert_eq!(snapshot(&rig.here).await, before);
        assert_eq!(run(&rig.here, &["for-each-ref", "refs/zeron"]).await, "");
        assert_eq!(
            run(&rig.here, &["show", &format!("{name}:edited.txt")]).await,
            "edited there"
        );
        assert_eq!(
            run(&rig.here, &["show", &format!("{name}:result.txt")]).await,
            "done there"
        );
        assert_eq!(
            run(&rig.here, &["rev-parse", &format!("{name}~1")]).await,
            result
        );

        std::fs::write(job.join("edited.txt"), "edited again\n").unwrap();
        let again = pack(&job, &back, "work-3", Some(&haves), MAX_WORK_BYTES)
            .await
            .unwrap();
        let second = fetch_branch(&rig.repos, &rig.here, &back, &again, &name, None)
            .await
            .unwrap();
        assert_eq!(
            second.branch, "zeron/reina-s-pc/feature-2",
            "a diverged result gets its own name"
        );
        std::fs::write(job.join("edited.txt"), "edited a third time\n").unwrap();
        let third = pack(&job, &back, "work-4", Some(&haves), MAX_WORK_BYTES)
            .await
            .unwrap();
        let replaced = fetch_branch(
            &rig.repos,
            &rig.here,
            &back,
            &third,
            &second.branch,
            Some(&second.commit),
        )
        .await
        .unwrap();
        assert_eq!(
            replaced.branch, second.branch,
            "the branch Zeron wrote last time moves to the newer result"
        );
        assert_eq!(
            run(
                &rig.here,
                &["show", &format!("{}:edited.txt", second.branch)]
            )
            .await,
            "edited a third time"
        );
        assert_eq!(snapshot(&rig.here).await, before);
    }

    #[test]
    fn the_ledger_survives_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        ledger_update(tmp.path(), |ledger| {
            ledger.kept.insert("key".into(), "/work/here".into());
        })
        .unwrap();
        assert_eq!(
            ledger(tmp.path()).kept.get("key").map(String::as_str),
            Some("/work/here")
        );
        assert_ne!(kept_key("a", "one"), kept_key("a", "two"));
    }
}
