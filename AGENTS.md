# Agent conventions for this fork

Local `main` is the integration branch; upstream is `origin` (zeronsh/zeron).
Never push, tag, or bump the version without Reina's explicit approval.

## Where to work

Every worktree carries its own 100G+ `target/`, so work in the main checkout
on `main` by default, whatever the size of the change. Take a worktree only
when another thread is already working in the main checkout: `git status
--short` shows changes you did not make, or Reina says other threads are
running. A thread that started on main stays there when others arrive; the
newcomers take worktrees. A peer that has not edited yet does not show, so
run `git status --short` again before your first edit and before each
commit; changes you did not make in a path you touched mean move to a
worktree.

- In the main checkout:
  - Commit only your own paths: `git commit -m "..." -- <paths>`. Never
    `git commit -a`, `git add .`, or `git add -A`.
  - Iterate with `cargo check -p <crate>`; run `cargo build` or `cargo test`
    only to verify.
  - Never switch branches here, and never revert, format, or stash files you
    did not change.
  - When done, quit your `Zeron Dev <N>` and report that the running app
    carries the old code until Reina rebuilds.
- In a worktree, `.maestro/worktree/<slug>` on its own branch:
  - Build with its own `CARGO_TARGET_DIR=$PWD/target`, never into the main
    checkout's `target/`.
  - Before your first cargo command in a worktree, whoever created it, run
    `ls -ld target /Volumes/ZeronBuild`. If `target` is missing or the
    volume is not mounted (a restart unmounts it), run
    `scripts/seed-worktree-target.sh` from the worktree; running it twice is
    harmless. It links `target/` and
    `apps/zgx/target` to a 24G RAM disk (`/Volumes/ZeronBuild`, mounted by
    `scripts/ram-target.sh`), so checks and narrow tests write nothing to
    the SSD, writes a git-ignored `.cargo/config.toml` that turns
    incremental compilation off, and runs `scripts/sweep-cold-targets.sh`,
    which moves any on-disk worktree `target/` idle over 3 days to
    `~/.Trash`. The first check there is cold (about 4 min). Zeron does not
    seed the worktrees it creates.
  - The seed also empties a RAM target idle over a day and removes those of
    deleted worktrees.
  - On the RAM disk run only `cargo check -p <crate>` and narrow tests
    (`cargo test -p <crate> --lib <filter>`, `--test <file>`, a small
    crate): up to 8G a worktree, so three busy ones fit. Never
    `cargo test -p zeron-engine` without `--lib` or `--test` (72 test
    binaries, 18G), `cargo build -p zeron`, or a `Zeron Dev <N>` bundle
    there: they fill the disk for every worktree.
    For a visual proof that has to precede the merge, first run
    `scripts/seed-worktree-target.sh --ssd`, which replaces the links with
    clones of the main checkout's targets on disk. Whole suites and the app
    build run once, on `main`, in the merge gate.
- Visual proofs run in an isolated Dev app on its own engine, port and data
  (`scripts/run-zgx-dev.sh`, which `zeron app launch --zgx` runs), never in
  `/Applications/Zeron.app`, which hosts the running sessions. Pick an `N` no other bundle uses and set
  `ZERON_DEV_ROOT`, `ZERON_DEV_APP_NAME`, `ZERON_DEV_BUNDLE_ID` and
  `ZERON_DEV_IPC_PORT` from it (`docs/app-api.md`, "Launching a Dev
  bundle to drive"); the defaults are shared by every checkout. Inspect and
  drive it with `zeron app` or the `app_inspect` and `app_drive` tools
  (`docs/app-api.md`), not computer use. `zeron app launch --zgx --mock` does
  the same for the zgx app.

## Heavy work: the PC first, one job at a time on the Mac

Builds, not agents, overload the Mac. Send what the PC can run to it with
Zeron's `run_on_device` (device `REINAMACCREDYPC`, needs Full access). Each
call syncs this checkout there first, uncommitted changes included, and
starts in its root:

- Rust, any crate: `./scripts/pc-cargo.ps1 check -p zeron-engine`,
  `./scripts/pc-cargo.ps1 test -p zeron-engine --lib <filter>`. The whole
  engine `--lib` suite is fine there (3 min). Quote a bare separator:
  `'--' --skip <name>`.
- `apps/zgx` Rust: `cd apps/zgx; ../../scripts/pc-cargo.ps1 check`, or
  `... test --bin zeron-zgx <filter>`. Most of `split_tests` (pane drags) fail
  there; run those on the Mac.
- Luau UI tests: `./scripts/pc-zgx-ui.ps1 [regex on test file names]`. The
  whole suite takes about 6 min there. It says what a screen does, not how it
  looks or moves: those proofs stay in a Dev app on the Mac.
- Pass `background: true` for anything that may pass 10 minutes: a first build
  of a checkout, or a whole suite.
- Exit 75 means the PC is short of memory or disk. That, an offline PC, and
  `transport: ... unreachable` or `readiness check timed out` (the sync is
  stuck even though the PC reads online) all mean the same: use the Mac queue
  below, do not retry in a loop.
- `scripts/pc-known-failures.txt` lists what always fails there. Rerun any
  other failure once on the PC, then on the Mac, before calling it a
  regression.
- The PC never compiles `cfg(unix)` or `cfg(target_os = "macos")` code. After
  a change to such code, and in the merge gate, check on the Mac.

What stays on the Mac (iOS, app builds, the merge gate)
queues on one lock, so only one heavy job runs at a time:
`lockf -k /tmp/zeron-heavy.lock nice -n 10 <cargo or xcodebuild command>`.
Start it in the background, since it may wait for a peer. Never wrap a command
that keeps running, such as a Dev app or a watcher. Shut down a simulator you
booted when you are done with it: `xcrun simctl shutdown <udid>`.

## Finishing a worktree: merge gate, then clean up

When the work is verified, run this gate from the main checkout and act on it
in the same hand-off, without waiting to be asked:

1. `git status --short` in the main checkout. Compare the tracked modified
   files against `git diff --name-only main...<branch>`. Any overlap means a
   peer is mid-edit in a file you touched: stop, report, leave the merge to
   Reina.
2. No overlap: `git merge --no-edit <branch>`. A conflict means abort
   (`git merge --abort`), report, stop.
3. Merge landed: build the crates you touched on `main` (`cargo build -p
   <crate>`; for `apps/zgx`, `cargo test` there plus
   `scripts/ci/test-zgx.sh ui <zgx>` for the Luau UI suite) and run the filtered tests of the modules you changed,
   which the worktree skipped. A failure means revert the merge commit and
   report.
4. Green: `git worktree remove --force .maestro/worktree/<slug>` and
   `git branch -d <branch>`. Quit your Dev app and move its
   `ZERON_DEV_ROOT` folder to `~/.Trash` (the dcg guard blocks recursive
   deletes; `mv` is the sanctioned path). A worktree Zeron made for your
   chat (under `~/.zeron/worktrees/`) stays, with its branch: Zeron
   recreates it at the chat's next turn if it is gone, and its cleanup is
   Reina's call.
5. Report the merge commit, the check you ran, and that the running app still
   carries the old code until Reina rebuilds.

Branches the gate refused stay in their worktree; say so in the hand-off so
the next session does not mistake them for abandoned.

## Tests

- Verification is required; new tests are not. Spacing, color, size, copy,
  and layout tweaks are proven with a `Zeron Dev <N>` screenshot, never a new
  UI fixture test that pins pixel bounds.
- A fix is proven by reproducing the bug before and after, in the reply. It
  leaves a test only when the cause cannot be seen at the changed line
  (timing, ordering, focus or window state, state carried across modules), a
  repeat is costly, or the bug has come back before. A wrong condition or
  value plain at the changed line gets none.
- When a test is warranted, add the assertion to a nearby test before writing
  a new case or building a new fixture.
- A small behavior change is proven by one run in a `Zeron Dev <N>` app,
  shown in the reply. It leaves a test only for one of those three reasons,
  not because the behavior is new.

## Build hygiene

- `[profile.dev]` uses `debug = "line-tables-only"` because macOS keeps every
  codegen `.o` in `target/debug/deps` and Cargo never prunes stale hashes.
  Do not raise it back to full debuginfo in a shared checkout.
- Run `scripts/gc-target.sh` before a `cargo build` or `cargo test`, in the
  main checkout or a worktree. It `cargo clean -p`s each workspace crate whose
  artifacts passed 8G, so stale codegen stops piling up while third-party
  deps stay built. It waits on cargo's lock, so a peer's build is safe.
- Never `cargo fmt --all` or `cargo fmt -p`; format only files you changed,
  each through stdin: `rustfmt --edition 2024 < f > f.tmp && mv f.tmp f`.
  `rustfmt <path>` also rewrites the file's `mod` children (`shell.rs`,
  `crates/engine/src/lib.rs`,
  `crates/engine/src/computer/mod.rs` and any other file with `mod x;`).
