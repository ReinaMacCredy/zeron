use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::repos::Repos;

pub const MAX_BUNDLE_BYTES: u64 = 50 * 1024 * 1024;
pub const BUNDLE_CHUNK_BYTES: usize = 2 * 1024 * 1024;

const REF_PREFIX: &str = "refs/zeron/move/";
const IDENTITY: [(&str, &str); 4] = [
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

fn failed(message: impl Into<String>) -> EngineError {
    EngineError::Other(message.into())
}

async fn git(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<String, EngineError> {
    let mut cmd = tokio::process::Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.as_std_mut().creation_flags(0x08000000);
        cmd.args(["-c", "core.longpaths=true"]);
    }
    cmd.current_dir(cwd).args(args).envs(env.iter().copied());
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let output = cmd
        .output()
        .await
        .map_err(|e| failed(format!("git {} failed to start: {e}", args[0])))?;
    if !output.status.success() {
        return Err(failed(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn is_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub async fn pack(cwd: &Path, bundle: &Path, id: &str) -> Result<WorkPackage, EngineError> {
    let tip = git(cwd, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], &[])
        .await
        .map_err(|_| failed("This chat's folder is not a git repository with a commit, so there is no code to move."))?;
    let branch = git(cwd, &["symbolic-ref", "--short", "--quiet", "HEAD"], &[])
        .await
        .ok()
        .filter(|branch| !branch.is_empty());
    let index = bundle.with_extension("index");
    let index_path = index.to_string_lossy().to_string();
    let index_env = [("GIT_INDEX_FILE", index_path.as_str())];
    let snapshot = async {
        // Seeded from the real index for its stat cache: a fresh one rehashes every file.
        let real = git(
            cwd,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            &[],
        )
        .await?;
        if tokio::fs::copy(&real, &index).await.is_err() {
            git(cwd, &["read-tree", "HEAD"], &index_env).await?;
        }
        git(cwd, &["add", "-A", ":/"], &index_env).await?;
        let tree = git(cwd, &["write-tree"], &index_env).await?;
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
    let bundled = git(
        cwd,
        &[
            "bundle",
            "create",
            "--quiet",
            &bundle.to_string_lossy(),
            &bundle_ref,
            "--not",
            "--remotes=origin",
        ],
        &[],
    )
    .await;
    let _ = git(cwd, &["update-ref", "-d", &bundle_ref], &[]).await;
    bundled?;
    let bundle_bytes = tokio::fs::metadata(bundle).await?.len();
    if bundle_bytes > MAX_BUNDLE_BYTES {
        return Err(failed(format!(
            "The work origin doesn't have yet is {} MB, more than the {} MB a move carries. Push the branch, then move the chat.",
            bundle_bytes >> 20,
            MAX_BUNDLE_BYTES >> 20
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

pub async fn apply(
    repos: &Repos,
    repo: &Path,
    bundle: &Path,
    package: &WorkPackage,
) -> Result<Landed, EngineError> {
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

async fn land(undo: &mut Undo<'_>, bundle: &Path) -> Result<Landed, EngineError> {
    let (repos, repo, package) = (undo.repos, undo.repo, undo.package);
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
    git(
        &path,
        &["read-tree", "-m", "-u", "HEAD", &package.snapshot],
        &[],
    )
    .await?;
    git(&path, &["reset", "--quiet"], &[]).await?;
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
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        run(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "origin.git"],
        )
        .await;
        run(&seed, &["init", "--quiet", "-b", "main"]).await;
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

        let package = pack(&rig.here, &rig.bundle, "move-1").await.unwrap();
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

        let package = pack(&rig.here, &rig.bundle, "move-2").await.unwrap();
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
        let mut package = pack(&rig.here, &rig.bundle, "move-3").await.unwrap();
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
}
