use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use crate::EngineError;
use crate::diff_sync::{SEE_EVERY_EDIT, copy_index, path_argument};
use crate::repos::Repos;

pub const MAX_BUNDLE_BYTES: u64 = 50 * 1024 * 1024;
// A read's reply holds the relay's echo replies behind it: on a link of a few dozen KB/s a 2 MiB read outlasted the 20 s echo deadline.
pub const BUNDLE_CHUNK_BYTES: usize = 256 * 1024;

pub(crate) const REF_PREFIX: &str = "refs/zeron/move/";
const MAX_SUBMODULE_DEPTH: usize = 16;
const SUBMODULE_LIMIT: Duration = Duration::from_secs(120);
pub(crate) const UNATTENDED: [(&str, &str); 6] = [
    ("GCM_INTERACTIVE", "never"),
    ("GIT_ASKPASS", ""),
    ("GIT_LFS_SKIP_SMUDGE", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("SSH_ASKPASS", ""),
    ("SSH_ASKPASS_REQUIRE", "never"),
];
pub(crate) const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Zeron"),
    ("GIT_AUTHOR_EMAIL", "zeron@localhost"),
    ("GIT_COMMITTER_NAME", "Zeron"),
    ("GIT_COMMITTER_EMAIL", "zeron@localhost"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkPackage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub tip: String,
    pub snapshot: String,
    pub bundle_ref: String,
    pub bundle_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub path: String,
    pub branch: String,
    pub checkout_id: Option<String>,
}

pub(crate) fn failed(message: impl Into<String>) -> EngineError {
    EngineError::Other(message.into())
}

pub(crate) async fn git_output(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<std::process::Output, EngineError> {
    git_fed(cwd, args, env, &[]).await
}

async fn git_fed(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    input: &[u8],
) -> Result<std::process::Output, EngineError> {
    let mut cmd = tokio::process::Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.as_std_mut().creation_flags(0x08000000);
        cmd.args(["-c", "core.longpaths=true"]);
    }
    cmd.current_dir(cwd).args(args).envs(env.iter().copied());
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    cmd.stdin(if input.is_empty() {
        std::process::Stdio::null()
    } else {
        std::process::Stdio::piped()
    });
    let run = async {
        let mut child = cmd.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input).await;
        }
        child.wait_with_output().await
    };
    run.await
        .map_err(|e| failed(format!("git {} failed to start: {e}", args[0])))
}

pub(crate) async fn git(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<String, EngineError> {
    let output = git_output(cwd, args, env).await?;
    printed(args[0], &output)
}

fn printed(command: &str, output: &std::process::Output) -> Result<String, EngineError> {
    if !output.status.success() {
        return Err(failed(format!(
            "git {command}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The folder's files as a tree, written through a copy of its index, whose file sizes and times
/// spare git reading every file.
pub(crate) async fn files_tree(
    cwd: &Path,
    index: &Path,
    overlooked: bool,
) -> Result<String, EngineError> {
    let path = index.to_string_lossy();
    let env = [("GIT_INDEX_FILE", path.as_ref())];
    let real = git(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        &[],
    )
    .await?;
    if !copy_index(PathBuf::from(real), index.to_path_buf()).await {
        git(cwd, &["read-tree", "HEAD"], &env).await?;
    }
    let run = async |args: &[&str], input: &[u8]| {
        let all = [&SEE_EVERY_EDIT[..], args].concat();
        printed(args[0], &git_fed(cwd, &all, &env, input).await?)
    };
    // Set by the checkout git was told to overlook in whole, or whose sparse rules leave files out.
    let args = [
        "config",
        "--type=bool",
        "--get-regexp",
        "^core\\.(ignorestat|sparsecheckout)$",
    ];
    let settings =
        String::from_utf8_lossy(&git_output(cwd, &args, &[]).await?.stdout).to_lowercase();
    if overlooked || settings.contains("core.ignorestat true") {
        let files = overlooked_files(cwd, &env).await?;
        if !files.is_empty() {
            for mark in ["--no-assume-unchanged", "--no-skip-worktree"] {
                run(&["update-index", mark, "-z", "--stdin"], &files).await?;
            }
        }
    }
    let add: &[&str] = if settings.contains("core.sparsecheckout true") {
        &["add", "-A", "--sparse", ":/"]
    } else {
        &["add", "-A", ":/"]
    };
    run(add, &[]).await?;
    run(&["write-tree"], &[]).await
}

/// The files git was told to overlook, each ended by a NUL. A file skipped and not in the folder is
/// left out: a sparse checkout marks those.
pub(crate) async fn overlooked_files(
    cwd: &Path,
    env: &[(&str, &str)],
) -> Result<Vec<u8>, EngineError> {
    let args = ["ls-files", "-v", "-z", "--", ":/"];
    let listed = git_output(cwd, &args, env).await?;
    printed(args[0], &listed)?;
    let mut files = Vec::new();
    for entry in listed.stdout.split(|byte| *byte == 0) {
        let [mark @ (b'a'..=b'z' | b'S'), b' ', path @ ..] = entry else {
            continue;
        };
        let skipped = mark.eq_ignore_ascii_case(&b's');
        if !skipped || cwd.join(path_argument(path)).symlink_metadata().is_ok() {
            files.extend_from_slice(path);
            files.push(0);
        }
    }
    Ok(files)
}

pub(crate) fn is_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn refuse_lfs(repo: &Path, tree: &str) -> Result<(), EngineError> {
    let found = git_output(
        repo,
        &[
            "grep",
            "--quiet",
            "--all-match",
            "--extended-regexp",
            "-e",
            r"^version https://(git-lfs[.]github[.]com|hawser[.]github[.]com)/spec/v1\r?$",
            "-e",
            r"^oid sha256:[0-9a-f]{64}\r?$",
            "-e",
            r"^size [0-9]+\r?$",
            tree,
            "--",
        ],
        &[],
    )
    .await?;
    match found.status.code() {
        Some(1) => Ok(()),
        Some(0) => Err(failed(
            "Chat moves do not support repositories with Git LFS files.",
        )),
        _ => Err(failed(
            "The checkout could not be checked for Git LFS files.",
        )),
    }
}

pub(crate) async fn gitlinks(
    repo: &Path,
    tree: &str,
) -> Result<BTreeMap<String, String>, EngineError> {
    let listing = git(repo, &["ls-tree", "-r", "-z", "--full-tree", tree], &[]).await?;
    Ok(listing
        .split('\0')
        .filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            let sha = meta.strip_prefix("160000 commit ")?;
            Some((path.to_string(), sha.to_string()))
        })
        .collect())
}

async fn index_gitlinks(
    repo: &Path,
) -> Result<(BTreeMap<String, String>, BTreeSet<String>), EngineError> {
    let listing = git(repo, &["ls-files", "--stage", "-z", "--full-name"], &[]).await?;
    let mut staged = BTreeMap::new();
    let mut unmerged = BTreeSet::new();
    for entry in listing.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let Some(rest) = meta.strip_prefix("160000 ") else {
            continue;
        };
        match rest.split_once(' ') {
            Some((sha, "0")) => {
                staged.insert(path.to_string(), sha.to_string());
            }
            _ => {
                unmerged.insert(path.to_string());
            }
        }
    }
    Ok((staged, unmerged))
}

async fn declared_submodules(repo: &Path, tree: &str) -> Result<BTreeSet<String>, EngineError> {
    let blob = format!("{tree}:.gitmodules");
    let listing = git_output(
        repo,
        &[
            "config",
            "--blob",
            &blob,
            "--null",
            "--get-regexp",
            r"^submodule\..*\.path$",
        ],
        &[],
    )
    .await?;
    Ok(String::from_utf8_lossy(&listing.stdout)
        .split('\0')
        .filter_map(|record| record.split_once('\n'))
        .map(|(_, path)| path.trim_end_matches('/').to_string())
        .collect())
}

type Checked = Pin<Box<dyn Future<Output = Result<(), EngineError>> + Send>>;

fn check_gitlinks(
    dir: PathBuf,
    links: BTreeMap<String, String>,
    declared: BTreeSet<String>,
    tip: Option<BTreeMap<String, String>>,
    prefix: String,
    depth: usize,
) -> Checked {
    Box::pin(async move {
        for (path, sha) in &links {
            let sub = dir.join(path);
            let shown = if prefix.is_empty() {
                path.clone()
            } else {
                format!("{prefix}/{path}")
            };
            let has_git = sub.join(".git").exists();
            if !declared.contains(path) {
                if has_git || tip.as_ref().is_some_and(|tip| tip.get(path) != Some(sha)) {
                    return Err(failed(format!(
                        "{shown} is an embedded git repository without a .gitmodules entry. Remove it or add it as a submodule, then move the chat again."
                    )));
                }
            } else if has_git {
                if depth > MAX_SUBMODULE_DEPTH {
                    return Err(failed(format!(
                        "Submodule nesting at {shown} is too deep to move."
                    )));
                }
                if prefix.is_empty()
                    && git(&sub, &["rev-parse", "--verify", "HEAD"], &[])
                        .await
                        .ok()
                        .as_ref()
                        != Some(sha)
                {
                    return Err(failed(format!(
                        "Submodule {shown} changed while preparing the move. Try moving the chat again."
                    )));
                }
                refuse_lfs(&sub, "HEAD").await?;
                let nested = gitlinks(&sub, "HEAD").await?;
                if !nested.is_empty() {
                    let declared = declared_submodules(&sub, "HEAD").await?;
                    check_gitlinks(
                        sub.clone(),
                        nested,
                        declared,
                        None,
                        shown.clone(),
                        depth + 1,
                    )
                    .await?;
                }
                let dirty = git(
                    &sub,
                    &[
                        "--no-optional-locks",
                        "status",
                        "--porcelain=v2",
                        "-z",
                        "--ignore-submodules=none",
                        "--untracked-files=normal",
                    ],
                    &[],
                )
                .await?;
                if !dirty.is_empty() {
                    return Err(failed(format!(
                        "Submodule {shown} has uncommitted changes. Commit and push them in the submodule, then move the chat again."
                    )));
                }
                let unpushed = git(
                    &sub,
                    &["rev-list", "-n", "1", "HEAD", "--not", "--remotes"],
                    &[],
                )
                .await;
                if !matches!(unpushed.as_deref(), Ok("")) {
                    return Err(failed(format!(
                        "Submodule {shown} is at commit {}, which is not on any remote tracking branch. Push the submodule commits (or fetch its remote branches), then move the chat again.",
                        &sha[..sha.len().min(12)]
                    )));
                }
                continue;
            }
            let leftover =
                std::fs::read_dir(&sub).is_ok_and(|mut entries| entries.next().is_some());
            if leftover {
                return Err(failed(format!(
                    "Submodule {shown} is not initialized but contains files that would be left behind. Remove or move them, then move the chat again."
                )));
            }
        }
        Ok(())
    })
}

pub async fn pack(
    cwd: &Path,
    bundle: &Path,
    id: &str,
    haves: Option<&[String]>,
    cap: u64,
) -> Result<WorkPackage, EngineError> {
    let tip = git(cwd, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], &[])
        .await
        .map_err(|_| failed("This chat's folder is not a git repository with a commit, so there is no code to move."))?;
    let branch = git(cwd, &["symbolic-ref", "--short", "--quiet", "HEAD"], &[])
        .await
        .ok()
        .filter(|branch| !branch.is_empty());
    let top = PathBuf::from(git(cwd, &["rev-parse", "--show-toplevel"], &[]).await?);
    refuse_lfs(&top, &tip).await?;
    let (staged, unmerged) = index_gitlinks(&top).await?;
    if !unmerged.is_empty() {
        return Err(failed(format!(
            "Submodule {} has merge conflicts. Resolve them, then move the chat again.",
            unmerged.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    let index = bundle.with_extension("index");
    let snapshot = async {
        let tree = files_tree(cwd, &index, false).await?;
        refuse_lfs(&top, &tree).await?;
        let links = gitlinks(&top, &tree).await?;
        if !links.is_empty() || !staged.is_empty() {
            let at_tip = gitlinks(&top, &tip).await?;
            let paths: BTreeSet<&String> =
                at_tip.keys().chain(staged.keys()).chain(links.keys()).collect();
            for path in paths {
                let in_index = staged.get(path);
                if in_index == at_tip.get(path) || in_index == links.get(path) {
                    continue;
                }
                return Err(failed(if in_index.is_none() {
                    format!(
                        "Submodule {path} is staged for removal while its directory remains. Remove the directory or commit the removal, then move the chat again."
                    )
                } else {
                    format!(
                        "Submodule {path} has a staged commit change that differs from its working tree. Commit it or update the submodule checkout, then move the chat again."
                    )
                }));
            }
            if !links.is_empty() {
                let declared = declared_submodules(&top, &tree).await?;
                check_gitlinks(top.clone(), links, declared, Some(at_tip), String::new(), 0)
                    .await?;
            }
        }
        git(
            cwd,
            &[
                "commit-tree",
                &tree,
                "-p",
                &tip,
                "-m",
                "Working tree moved with its chat",
            ],
            &IDENTITY,
        )
        .await
    }
    .await;
    let _ = tokio::fs::remove_file(&index).await;
    let snapshot = snapshot?;
    let bundle_ref = format!("{REF_PREFIX}{id}");
    git(cwd, &["update-ref", &bundle_ref, &snapshot], &[]).await?;
    let bundle_path = bundle.to_string_lossy();
    let mut create = vec!["bundle", "create", "--quiet", &bundle_path, &bundle_ref];
    match haves {
        // Only what the receiver said it has: origin may hold none of this branch.
        Some(haves) if !haves.is_empty() => {
            create.push("--not");
            create.extend(haves.iter().map(String::as_str));
        }
        Some(_) => {}
        None => create.extend(["--not", "--remotes=origin"]),
    }
    let bundled = git(cwd, &create, &[]).await;
    let _ = git(cwd, &["update-ref", "-d", &bundle_ref], &[]).await;
    bundled?;
    let bundle_bytes = tokio::fs::metadata(bundle).await?.len();
    if bundle_bytes > cap {
        return Err(failed(format!(
            "The work the other device doesn't have yet is {} MB, more than the {} MB Zeron carries. Push the branch, then try again.",
            bundle_bytes >> 20,
            cap >> 20
        )));
    }
    Ok(WorkPackage {
        branch,
        tip,
        snapshot,
        bundle_ref,
        bundle_bytes,
    })
}

struct Undo<'a> {
    repos: &'a Repos,
    repo: &'a Path,
    package: &'a WorkPackage,
    worktree: Option<PathBuf>,
    created_branch: Option<String>,
    moved_branch: Option<(String, String)>,
}

impl Undo<'_> {
    async fn run(self) {
        if let Some(path) = &self.worktree {
            let _ = self.repos.delete_worktree(self.repo, path).await;
        }
        let tip = self.package.tip.as_str();
        if let Some(branch) = &self.created_branch {
            let name = format!("refs/heads/{branch}");
            let _ = git(self.repo, &["update-ref", "-d", &name, tip], &[]).await;
        }
        if let Some((branch, old)) = &self.moved_branch {
            let name = format!("refs/heads/{branch}");
            let _ = git(self.repo, &["update-ref", &name, old, tip], &[]).await;
        }
        let _ = git(
            self.repo,
            &["update-ref", "-d", &self.package.bundle_ref],
            &[],
        )
        .await;
    }
}

pub(crate) async fn validate(repo: &Path, package: &WorkPackage) -> Result<(), EngineError> {
    let ref_name = package.bundle_ref.as_str();
    let ref_ok = ref_name.strip_prefix(REF_PREFIX).is_some_and(|id| {
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !ref_ok || !is_sha(&package.tip) || !is_sha(&package.snapshot) {
        return Err(failed(
            "The moved work names commits this device can't read.",
        ));
    }
    if let Some(branch) = &package.branch
        && (branch.starts_with('-')
            || git(repo, &["check-ref-format", "--branch", branch], &[])
                .await
                .is_err())
    {
        return Err(failed(format!(
            "The moved work's branch name isn't valid here: {branch}"
        )));
    }
    Ok(())
}

pub async fn apply(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
) -> Result<Landed, EngineError> {
    validate(repo, package).await?;
    let ref_name = package.bundle_ref.as_str();
    let mut undo = Undo {
        repos,
        repo,
        package,
        worktree: None,
        created_branch: None,
        moved_branch: None,
    };
    match land(&mut undo, bundle).await {
        Ok(landed) => {
            let _ = git(repo, &["update-ref", "-d", ref_name], &[]).await;
            Ok(landed)
        }
        Err(err) => {
            undo.run().await;
            Err(err)
        }
    }
}

pub(crate) async fn receive(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
) -> Result<Vec<String>, EngineError> {
    let bundle_path = bundle.to_string_lossy().to_string();
    let spec = format!("+{0}:{0}", package.bundle_ref);
    let fetch = [
        "fetch",
        "--quiet",
        "--no-tags",
        bundle_path.as_str(),
        spec.as_str(),
    ];
    if git(repo, &fetch, &[]).await.is_err() {
        // The bundle builds on commits origin has; this clone may be behind it.
        let _ = repos.fetch_all(repo).await;
        git(repo, &fetch, &[]).await.map_err(|_| {
            failed("This device's copy of the repository lacks the commits the work builds on, even after fetching. Push the branch from the other device, or fetch here, then move the chat again.")
        })?;
    }
    let parents = git(
        repo,
        &["rev-list", "--parents", "-n", "1", &package.bundle_ref],
        &[],
    )
    .await?;
    if parents != format!("{} {}", package.snapshot, package.tip) {
        return Err(failed(
            "The moved work doesn't match what the other device described.",
        ));
    }
    refuse_lfs(repo, &package.snapshot).await?;
    let links = gitlinks(repo, &package.snapshot).await?;
    let mut submodules = Vec::new();
    if !links.is_empty() {
        let at_tip = gitlinks(repo, &package.tip).await?;
        let declared = declared_submodules(repo, &package.snapshot).await?;
        for (path, sha) in &links {
            if declared.contains(path) {
                submodules.push(path.clone());
            } else if at_tip.get(path) != Some(sha) {
                return Err(failed(format!(
                    "{path} is an embedded git repository without a .gitmodules entry and cannot be moved."
                )));
            }
        }
    }
    Ok(submodules)
}

pub(crate) async fn checkout_submodules(
    path: &Path,
    submodules: &[String],
) -> Result<(), EngineError> {
    if submodules.is_empty() {
        return Ok(());
    }
    let mut update = vec!["submodule", "update", "--init", "--recursive", "--"];
    update.extend(submodules.iter().map(String::as_str));
    match tokio::time::timeout(SUBMODULE_LIMIT, git(path, &update, &UNATTENDED)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(err)) => Err(failed(format!(
            "The submodules could not be checked out here ({err}). Push the submodule commits and check repository access on this device, then move the chat again."
        ))),
        Err(_) => Err(failed(
            "Checking out the submodules took too long. Check network speed or repository access on this device, then move the chat again.",
        )),
    }
}

pub(crate) async fn checkout_tree(
    path: &Path,
    package: &WorkPackage,
    submodules: &[String],
) -> Result<(), EngineError> {
    git(
        path,
        &["read-tree", "-m", "-u", "HEAD", &package.snapshot],
        &[],
    )
    .await?;
    checkout_submodules(path, submodules).await?;
    git(path, &["reset", "--quiet"], &[]).await?;
    Ok(())
}

async fn land(undo: &mut Undo<'_>, bundle: &Path) -> Result<Landed, EngineError> {
    let (repos, repo, package) = (undo.repos, undo.repo, undo.package);
    let submodules = receive(repos, repo, bundle, package).await?;
    let worktree = repos.create_worktree(repo, &package.tip).await?;
    let path = PathBuf::from(&worktree.path);
    undo.worktree = Some(path.clone());
    let mut branch = worktree.branch.clone();
    if let Some(wanted) = &package.branch {
        let head = format!("refs/heads/{wanted}");
        match git(repo, &["rev-parse", "--verify", "--quiet", &head], &[]).await {
            Err(_) => {
                git(&path, &["branch", "-m", "--", &branch, wanted], &[]).await?;
                undo.created_branch = Some(wanted.clone());
                branch = wanted.clone();
            }
            Ok(old) => {
                let listing = git(repo, &["worktree", "list", "--porcelain"], &[]).await?;
                let checked_out = listing
                    .lines()
                    .any(|line| line.strip_prefix("branch ") == Some(head.as_str()));
                let forward = old == package.tip
                    || git(
                        repo,
                        &["merge-base", "--is-ancestor", &old, &package.tip],
                        &[],
                    )
                    .await
                    .is_ok();
                if !checked_out && forward {
                    if old != package.tip {
                        git(repo, &["update-ref", &head, &package.tip, &old], &[]).await?;
                        undo.moved_branch = Some((wanted.clone(), old));
                    }
                    git(&path, &["symbolic-ref", "HEAD", &head], &[]).await?;
                    let _ = git(repo, &["branch", "-D", &branch], &[]).await;
                    branch = wanted.clone();
                }
            }
        }
    }
    checkout_tree(&path, package, &submodules).await?;
    let checkout_id = repos
        .checkout_identity(&path)
        .await
        .ok()
        .map(|checkout| checkout.id);
    Ok(Landed {
        path: worktree.path,
        branch,
        checkout_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(cwd: &Path, args: &[&str]) -> String {
        git(cwd, args, &IDENTITY)
            .await
            .unwrap_or_else(|err| panic!("git {args:?}: {err}"))
    }

    struct Rig {
        _tmp: tempfile::TempDir,
        here: PathBuf,
        there: PathBuf,
        bundle: PathBuf,
        repos: Repos,
    }

    async fn rig() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        run(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "origin.git"],
        )
        .await;
        run(&seed, &["init", "--quiet", "-b", "main"]).await;
        // (Git for Windows checks files out with CRLF unless told not to.)
        std::fs::write(seed.join(".gitattributes"), "* -text\n").unwrap();
        std::fs::write(seed.join(".gitignore"), "secret.env\n").unwrap();
        std::fs::write(seed.join("kept.txt"), "kept\n").unwrap();
        std::fs::write(seed.join("edited.txt"), "before\n").unwrap();
        std::fs::write(seed.join("removed.txt"), "going\n").unwrap();
        run(&seed, &["add", "-A"]).await;
        run(&seed, &["commit", "--quiet", "-m", "base"]).await;
        run(
            &seed,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        )
        .await;
        run(&seed, &["push", "--quiet", "origin", "main"]).await;
        for name in ["here", "there"] {
            run(
                &root,
                &["clone", "--quiet", &origin.to_string_lossy(), name],
            )
            .await;
        }
        let repos =
            Repos::with_worktrees_root(&root.join("data"), "device-there", root.join("worktrees"));
        Rig {
            here: root.join("here"),
            there: root.join("there"),
            bundle: root.join("move.bundle"),
            repos,
            _tmp: tmp,
        }
    }

    async fn dirty_feature(here: &Path) -> String {
        run(here, &["switch", "--quiet", "-c", "feature"]).await;
        std::fs::write(here.join("committed.txt"), "unpushed\n").unwrap();
        run(here, &["add", "committed.txt"]).await;
        run(here, &["commit", "--quiet", "-m", "unpushed work"]).await;
        std::fs::write(here.join("edited.txt"), "after\n").unwrap();
        std::fs::write(here.join("staged.txt"), "staged\n").unwrap();
        run(here, &["add", "staged.txt"]).await;
        std::fs::create_dir_all(here.join("new")).unwrap();
        std::fs::write(here.join("new/untracked.txt"), "untracked\n").unwrap();
        std::fs::write(here.join("secret.env"), "ignored\n").unwrap();
        std::fs::remove_file(here.join("removed.txt")).unwrap();
        run(here, &["rev-parse", "HEAD"]).await
    }

    async fn status(cwd: &Path) -> Vec<String> {
        let mut lines: Vec<String> = run(cwd, &["status", "--porcelain", "--untracked-files=all"])
            .await
            .lines()
            .map(|line| line.trim().to_string())
            .collect();
        lines.sort();
        lines
    }

    #[tokio::test]
    async fn the_branch_its_unpushed_commit_and_the_working_tree_land_in_a_new_worktree() {
        let rig = rig().await;
        let tip = dirty_feature(&rig.here).await;
        let before = run(&rig.here, &["status", "--porcelain"]).await;

        let package = pack(&rig.here, &rig.bundle, "move-1", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap();
        assert_eq!(package.branch.as_deref(), Some("feature"));
        assert_eq!(package.tip, tip);
        assert_eq!(run(&rig.here, &["status", "--porcelain"]).await, before);
        assert_eq!(run(&rig.here, &["for-each-ref", "refs/zeron"]).await, "");

        let there_before = run(&rig.there, &["status", "--porcelain", "--branch"]).await;
        let landed = apply(&rig.repos, &rig.there, &rig.bundle, &package)
            .await
            .unwrap();
        let path = PathBuf::from(&landed.path);
        assert_eq!(landed.branch, "feature");
        assert_eq!(
            run(&path, &["symbolic-ref", "--short", "HEAD"]).await,
            "feature"
        );
        assert_eq!(run(&path, &["rev-parse", "HEAD"]).await, tip);
        assert_eq!(
            status(&path).await,
            [
                "?? new/untracked.txt",
                "?? staged.txt",
                "D removed.txt",
                "M edited.txt"
            ]
        );
        assert_eq!(
            std::fs::read_to_string(path.join("edited.txt")).unwrap(),
            "after\n"
        );
        assert_eq!(
            std::fs::read_to_string(path.join("committed.txt")).unwrap(),
            "unpushed\n"
        );
        assert!(!path.join("secret.env").exists());
        assert_eq!(
            run(&rig.there, &["status", "--porcelain", "--branch"]).await,
            there_before
        );
        assert_eq!(run(&rig.there, &["for-each-ref", "refs/zeron"]).await, "");
        assert_eq!(run(&rig.there, &["branch", "--list", "zeron/*"]).await, "");
    }

    #[tokio::test]
    async fn a_branch_in_use_there_is_left_alone_and_the_work_lands_beside_it() {
        let rig = rig().await;
        let tip = dirty_feature(&rig.here).await;
        run(&rig.there, &["switch", "--quiet", "-c", "feature"]).await;
        std::fs::write(rig.there.join("theirs.txt"), "theirs\n").unwrap();
        run(&rig.there, &["add", "theirs.txt"]).await;
        run(&rig.there, &["commit", "--quiet", "-m", "their own work"]).await;
        let theirs = run(&rig.there, &["rev-parse", "feature"]).await;

        let package = pack(&rig.here, &rig.bundle, "move-2", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap();
        let landed = apply(&rig.repos, &rig.there, &rig.bundle, &package)
            .await
            .unwrap();
        assert!(landed.branch.starts_with("zeron/"), "{}", landed.branch);
        assert_eq!(
            run(Path::new(&landed.path), &["rev-parse", "HEAD"]).await,
            tip
        );
        assert_eq!(run(&rig.there, &["rev-parse", "feature"]).await, theirs);
        assert_eq!(status(&rig.there).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_package_that_cannot_land_leaves_nothing_behind() {
        let rig = rig().await;
        dirty_feature(&rig.here).await;
        let mut package = pack(&rig.here, &rig.bundle, "move-3", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap();
        package.tip = run(&rig.here, &["rev-parse", "origin/main"]).await;
        let worktrees = run(&rig.there, &["worktree", "list"]).await;

        apply(&rig.repos, &rig.there, &rig.bundle, &package)
            .await
            .unwrap_err();
        assert_eq!(run(&rig.there, &["worktree", "list"]).await, worktrees);
        assert_eq!(run(&rig.there, &["for-each-ref", "refs/zeron"]).await, "");
        assert_eq!(
            run(&rig.there, &["branch", "--list", "feature", "zeron/*"]).await,
            ""
        );
    }

    #[tokio::test]
    async fn a_repository_with_git_lfs_files_is_refused() {
        let rig = rig().await;
        std::fs::write(
            rig.here.join("model.bin"),
            format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
                "a".repeat(64)
            ),
        )
        .unwrap();
        let err = pack(&rig.here, &rig.bundle, "move-4", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Git LFS"), "{err}");
        assert_eq!(run(&rig.here, &["for-each-ref", "refs/zeron"]).await, "");
    }

    #[tokio::test]
    async fn a_submodule_moves_at_its_pushed_commit_and_a_dirty_or_unpushed_one_is_refused() {
        unsafe { std::env::set_var("GIT_ALLOW_PROTOCOL", "file:https:ssh:git") };
        let rig = rig().await;
        let root = rig.here.parent().unwrap().to_path_buf();
        let lib = root.join("lib.git");
        run(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "lib.git"],
        )
        .await;
        let lib_seed = root.join("lib-seed");
        std::fs::create_dir_all(&lib_seed).unwrap();
        run(&lib_seed, &["init", "--quiet", "-b", "main"]).await;
        std::fs::write(lib_seed.join(".gitattributes"), "* -text\n").unwrap();
        std::fs::write(lib_seed.join("lib.txt"), "one\n").unwrap();
        run(&lib_seed, &["add", "-A"]).await;
        run(&lib_seed, &["commit", "--quiet", "-m", "lib"]).await;
        run(
            &lib_seed,
            &["push", "--quiet", &lib.to_string_lossy(), "main"],
        )
        .await;
        run(
            &rig.here,
            &[
                "submodule",
                "--quiet",
                "add",
                &lib.to_string_lossy(),
                "vendor/lib",
            ],
        )
        .await;
        run(&rig.here, &["commit", "--quiet", "-m", "vendor the lib"]).await;
        let sub = rig.here.join("vendor/lib");

        std::fs::write(sub.join("scratch.txt"), "dirty\n").unwrap();
        let err = pack(&rig.here, &rig.bundle, "move-5", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("uncommitted changes"), "{err}");

        std::fs::remove_file(sub.join("scratch.txt")).unwrap();
        std::fs::write(sub.join("lib.txt"), "two\n").unwrap();
        run(&sub, &["commit", "--quiet", "-am", "lib two"]).await;
        let bumped = run(&sub, &["rev-parse", "HEAD"]).await;
        let err = pack(&rig.here, &rig.bundle, "move-6", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("not on any remote tracking branch"),
            "{err}"
        );

        run(&sub, &["push", "--quiet", "origin", "HEAD:main"]).await;
        let package = pack(&rig.here, &rig.bundle, "move-7", None, MAX_BUNDLE_BYTES)
            .await
            .unwrap();
        let worktrees = run(&rig.there, &["worktree", "list"]).await;
        let away = root.join("lib-away.git");
        std::fs::rename(&lib, &away).unwrap();
        let err = apply(&rig.repos, &rig.there, &rig.bundle, &package)
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("could not be checked out"),
            "{err}"
        );
        assert_eq!(run(&rig.there, &["worktree", "list"]).await, worktrees);

        std::fs::rename(&away, &lib).unwrap();
        let landed = apply(&rig.repos, &rig.there, &rig.bundle, &package)
            .await
            .unwrap();
        let path = PathBuf::from(&landed.path);
        assert_eq!(
            run(&path.join("vendor/lib"), &["rev-parse", "HEAD"]).await,
            bumped
        );
        assert_eq!(
            std::fs::read_to_string(path.join("vendor/lib/lib.txt")).unwrap(),
            "two\n"
        );
        assert_eq!(status(&path).await, ["M vendor/lib"]);
    }
}
