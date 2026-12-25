use std::path::Path;

use zeron_proto::compare::{CompareMerge, KeepOutcome};

pub(crate) async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.as_std_mut().creation_flags(0x08000000);
        cmd.args(["-c", "core.longpaths=true"]);
    }
    let output = cmd
        .args(["-c", "core.quotepath=false", "-C"])
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("git failed to start: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let message = [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("git exited with an error");
    Err(format!("git: {message}"))
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// Paths a worktree changed against `base`: committed, uncommitted and untracked.
pub async fn changed_files(worktree: &Path, base: &str) -> Result<Vec<String>, String> {
    let mut files = lines(&git(worktree, &["diff", "--name-only", base]).await?);
    files.extend(lines(
        &git(worktree, &["ls-files", "--others", "--exclude-standard"]).await?,
    ));
    files.sort();
    files.dedup();
    Ok(files)
}

/// Uncommitted tracked changes; untracked files do not count.
pub async fn dirty(checkout: &Path) -> Result<bool, String> {
    Ok(
        !git(checkout, &["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty(),
    )
}

/// Commits the kept worktree's changes and merges its branch into a clean
/// `source`; a conflict is aborted, so no merge is ever left in progress.
pub async fn merge_kept(
    source: &Path,
    worktree: &Path,
    branch: &str,
    base: &str,
    message: &str,
) -> KeepOutcome {
    match merge(source, worktree, branch, base, message).await {
        Ok(outcome) => outcome,
        Err(message) => KeepOutcome::Failed { message },
    }
}

async fn merge(
    source: &Path,
    worktree: &Path,
    branch: &str,
    base: &str,
    message: &str,
) -> Result<KeepOutcome, String> {
    let kept = |merge: Option<CompareMerge>| KeepOutcome::Kept {
        merged: merge.is_some(),
        merge,
    };
    if changed_files(worktree, base).await?.is_empty() {
        return Ok(kept(None));
    }
    if dirty(source).await? {
        return Ok(KeepOutcome::Dirty);
    }
    let on = git(worktree, &["symbolic-ref", "-q", "--short", "HEAD"])
        .await
        .unwrap_or_default();
    if on != branch {
        return Ok(KeepOutcome::Failed {
            message: format!(
                "the answer's worktree is no longer on its branch {branch}; check that branch out in {} to keep this answer",
                worktree.display()
            ),
        });
    }
    if !git(worktree, &["status", "--porcelain"]).await?.is_empty() {
        git(worktree, &["add", "-A"]).await?;
        git(worktree, &["commit", "-q", "-m", message]).await?;
    }
    let pre_head = git(source, &["rev-parse", "HEAD"]).await?;
    if let Err(error) = git(source, &["merge", "--no-ff", "-m", message, branch]).await {
        if git(source, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .await
            .is_err()
        {
            return Ok(KeepOutcome::Failed { message: error });
        }
        let files = lines(&git(source, &["diff", "--name-only", "--diff-filter=U"]).await?);
        if let Err(abort) = git(source, &["merge", "--abort"]).await {
            return Ok(KeepOutcome::Failed {
                message: format!(
                    "the merge stopped on conflicts in {} and could not be undone ({abort}); run git merge --abort in {}",
                    files.join(", "),
                    source.display()
                ),
            });
        }
        return Ok(KeepOutcome::Conflict { files });
    }
    let commit = git(source, &["rev-parse", "HEAD"]).await?;
    let files = lines(&git(source, &["diff", "--name-only", &pre_head, &commit]).await?);
    Ok(kept(Some(CompareMerge {
        pre_head,
        commit,
        files,
    })))
}

/// Resets `source` to before the merge only while HEAD is still that merge
/// and nothing is uncommitted; `false` leaves the merge in place.
pub async fn undo_merge(source: &Path, merge: &CompareMerge) -> Result<bool, String> {
    if git(source, &["rev-parse", "HEAD"]).await? != merge.commit || dirty(source).await? {
        return Ok(false);
    }
    // (--keep, not --hard: git refuses where a new file of the person's would be overwritten.)
    git(source, &["reset", "-q", "--keep", &merge.pre_head]).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args).await.unwrap()
    }

    /// A repo with one commit and a worktree on its own branch, as Compare makes one.
    async fn scratch() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        std::path::PathBuf,
        String,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::create_dir(&source).unwrap();
        run(&source, &["init", "-q", "-b", "main"]).await;
        run(&source, &["config", "user.name", "Test"]).await;
        run(&source, &["config", "user.email", "test@example.com"]).await;
        // (Git for Windows checks files out with CRLF unless told not to.)
        std::fs::write(source.join(".gitattributes"), "* -text\n").unwrap();
        std::fs::write(source.join("a.md"), "one\n").unwrap();
        run(&source, &["add", "-A"]).await;
        run(&source, &["commit", "-q", "-m", "base"]).await;
        let base = run(&source, &["rev-parse", "HEAD"]).await;
        let worktree = dir.path().join("child");
        run(
            &source,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "zeron/child",
                worktree.to_str().unwrap(),
                &base,
            ],
        )
        .await;
        (dir, source, worktree, base)
    }

    async fn merging(source: &Path) -> bool {
        git(source, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn a_clean_checkout_takes_the_kept_answer_as_a_merge_and_undo_resets_it() {
        let (_dir, source, worktree, base) = scratch().await;
        std::fs::write(worktree.join("hero.md"), "kept\n").unwrap();
        let outcome = merge_kept(
            &source,
            &worktree,
            "zeron/child",
            &base,
            "Compare: Codex's answer",
        )
        .await;
        let KeepOutcome::Kept {
            merged: true,
            merge: Some(merge),
        } = outcome
        else {
            panic!("expected a merge, got {outcome:?}");
        };
        assert_eq!(merge.pre_head, base);
        assert_eq!(merge.files, ["hero.md"]);
        assert_eq!(
            std::fs::read_to_string(source.join("hero.md")).unwrap(),
            "kept\n"
        );
        assert_eq!(
            run(&worktree, &["log", "-1", "--format=%s"]).await,
            "Compare: Codex's answer"
        );
        assert_eq!(
            run(&source, &["rev-list", "--count", "--merges", "HEAD"]).await,
            "1"
        );
        assert!(undo_merge(&source, &merge).await.unwrap());
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, base);
        assert!(!source.join("hero.md").exists());
    }

    #[tokio::test]
    async fn a_child_that_changed_nothing_is_kept_without_a_merge() {
        let (_dir, source, worktree, base) = scratch().await;
        let outcome = merge_kept(&source, &worktree, "zeron/child", &base, "m").await;
        assert_eq!(
            outcome,
            KeepOutcome::Kept {
                merged: false,
                merge: None
            }
        );
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, base);
    }

    #[tokio::test]
    async fn a_conflict_is_aborted_and_named() {
        let (_dir, source, worktree, base) = scratch().await;
        std::fs::write(worktree.join("a.md"), "theirs\n").unwrap();
        std::fs::write(source.join("a.md"), "ours\n").unwrap();
        run(&source, &["commit", "-q", "-am", "ours"]).await;
        let head = run(&source, &["rev-parse", "HEAD"]).await;
        let outcome = merge_kept(&source, &worktree, "zeron/child", &base, "m").await;
        assert_eq!(
            outcome,
            KeepOutcome::Conflict {
                files: vec!["a.md".into()]
            }
        );
        assert!(!merging(&source).await, "no merge left in progress");
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, head);
        assert!(run(&source, &["status", "--porcelain"]).await.is_empty());
    }

    #[tokio::test]
    async fn a_dirty_checkout_is_refused_and_nothing_is_committed() {
        let (_dir, source, worktree, base) = scratch().await;
        std::fs::write(worktree.join("hero.md"), "kept\n").unwrap();
        std::fs::write(source.join("a.md"), "mine, unsaved\n").unwrap();
        let outcome = merge_kept(&source, &worktree, "zeron/child", &base, "m").await;
        assert_eq!(outcome, KeepOutcome::Dirty);
        assert_eq!(run(&worktree, &["rev-parse", "HEAD"]).await, base);
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, base);
        assert_eq!(
            std::fs::read_to_string(source.join("a.md")).unwrap(),
            "mine, unsaved\n"
        );
    }

    #[tokio::test]
    async fn undo_leaves_the_merge_once_head_moved_or_the_tree_is_dirty() {
        let (_dir, source, worktree, base) = scratch().await;
        std::fs::write(worktree.join("hero.md"), "kept\n").unwrap();
        let KeepOutcome::Kept {
            merge: Some(merge), ..
        } = merge_kept(&source, &worktree, "zeron/child", &base, "m").await
        else {
            panic!("expected a merge");
        };
        std::fs::write(source.join("hero.md"), "edited after\n").unwrap();
        assert!(!undo_merge(&source, &merge).await.unwrap());
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, merge.commit);
        run(&source, &["commit", "-q", "-am", "later"]).await;
        assert!(!undo_merge(&source, &merge).await.unwrap());
        assert_ne!(run(&source, &["rev-parse", "HEAD"]).await, merge.pre_head);

        let (_dir, source, worktree, base) = scratch().await;
        std::fs::remove_file(worktree.join("a.md")).unwrap();
        let KeepOutcome::Kept {
            merge: Some(merge), ..
        } = merge_kept(&source, &worktree, "zeron/child", &base, "m").await
        else {
            panic!("expected a merge");
        };
        std::fs::write(source.join("a.md"), "mine, new\n").unwrap();
        assert!(!undo_merge(&source, &merge).await.unwrap_or(false));
        assert_eq!(
            std::fs::read_to_string(source.join("a.md")).unwrap(),
            "mine, new\n"
        );
        assert_eq!(run(&source, &["rev-parse", "HEAD"]).await, merge.commit);
    }
}
