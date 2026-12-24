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
  - Iterate with `cargo check -p <crate>`; run `cargo test` only to verify, and
    `cargo build` only for a binary you will run.
  - Never switch branches here, and never revert, format, or stash files you
    did not change.
  - When done, quit your `Zeron Dev <N>` and report that the running app
    carries the old code until Reina rebuilds.
- In a worktree, `.maestro/worktree/<slug>` on its own branch:
  - Build with its own `CARGO_TARGET_DIR=$PWD/target`, never into the main
    checkout's `target/`.
  - `cargo check` and `cargo test` need no setup: they build on the PC (see
    "Heavy work"). Before the first command that builds on this Mac
    (`cargo build`, `ZERON_MAC=... cargo`, an iOS core), whoever created the
    worktree, run `ls -ld target /Volumes/ZeronBuild`. If `target` is missing or the
    volume is not mounted (a restart unmounts it), run
    `scripts/seed-worktree-target.sh` from the worktree; running it twice is
    harmless. It links `target/` and
    `apps/zgx/target` to a 16G RAM disk (`/Volumes/ZeronBuild`, mounted by
    `scripts/ram-target.sh`), so those builds write nothing to
    the SSD, writes a git-ignored `.cargo/config.toml` that turns
    incremental compilation off, and runs `scripts/sweep-cold-targets.sh`,
    which moves any on-disk worktree `target/` idle over 3 days to
    `~/.Trash`. The first build there is cold (about 4 min). Zeron does not
    seed the worktrees it creates.
  - The seed also empties a RAM target idle over a day and removes those of
    deleted worktrees.
  - On the RAM disk build only what `ZERON_MAC` keeps here, narrowed
    (`check -p <crate>`, `test -p <crate> --test <file>`, a small crate): up
    to 8G a worktree, so two busy ones fit. Never
    `cargo test -p zeron-engine` without `--lib` or `--test` (72 test
    binaries, 18G), `cargo build -p zeron`, or a `Zeron Dev <N>` bundle
    there: they fill the disk for every worktree.
    For a visual proof that has to precede the merge, first run
    `scripts/seed-worktree-target.sh --ssd`, which replaces the links with
    clones of the main checkout's targets on disk. Whole suites and the app
    build run once, in the merge gate.
- Visual proofs run in an isolated Dev app on its own engine, port and data
  (`scripts/run-zgx-dev.sh`, which `zeron app launch --zgx` runs), never in
  `/Applications/Zeron.app`, which hosts the running sessions. Pick an `N` no other bundle uses and set
  `ZERON_DEV_ROOT`, `ZERON_DEV_APP_NAME`, `ZERON_DEV_BUNDLE_ID` and
  `ZERON_DEV_IPC_PORT` from it (`docs/app-api.md`, "Launching a Dev
  bundle to drive"); the defaults are shared by every checkout. Inspect and
  drive it with `zeron app` or the `app_inspect` and `app_drive` tools
  (`docs/app-api.md`), not computer use. `zeron app launch --zgx --mock` does
  the same for the zgx app.

## Heavy work: type the plain command, it picks the machine

Builds, not agents, overload the Mac. In every zeron-fork and zgx checkout
`cargo`, `xcodebuild` and `xcrun` on PATH are `scripts/heavy`, which sends
the work to the right machine and runs one heavy job at a time on each.
Start heavy commands in the background, since they may wait their turn. If
`command -v cargo` is not `~/.local/bin/cargo`, run `scripts/heavy install`
from the main checkout; `scripts/heavy uninstall` turns all of it off.

- `cargo check`, `clippy`, `test` and `nextest` run on Reina's PC, from any
  checkout or worktree, uncommitted changes included, with the output and exit
  code you would get here. A busy PC means waiting there, never moving the job
  to the Mac: that is Reina's decision (2026-12-22).
- `cargo build`, iOS and Android targets, `xcodebuild` and app builds run on
  this Mac, in turn. Do not add `lockf` or `nice`: a check or test inside
  `lockf` is refused. Any other heavy command goes in turn as
  `scripts/heavy <command>`; `scripts/heavy status` shows who has the Mac.
- Keep each turn on this Mac short. A script that calls `cargo` or
  `xcodebuild` runs plain, never under `scripts/heavy`: those commands take
  the turn themselves and give it back between steps, and a single command
  goes ahead of a script in the line. Wrap only the one heavy command that is
  neither. From 2026-12-22 to 12-25 script turns averaged 9.8 min against
  2.7 min for single commands and held the Mac for 23.6 of its 36.8 busy
  hours, while all jobs together waited 237 hours.
- Check what a queued job needs before it queues, not inside it: free disk
  space, the folder, the files it reads. Four scripts waited 14.8 hours in all
  to stop in under 4 minutes on their own free-space check.
- Before a test or build that stays on this Mac, get `cargo check` of the
  same crates green (it runs on the PC, or here with `ZERON_MAC` for Unix-only
  code). Five cargo jobs waited 6.7 hours to stop on a compile error.
- The PC is Windows and never compiles `cfg(unix)` or
  `cfg(target_os = "macos")` code, so its green says nothing about such code.
  After changing some, check it here with the reason in `ZERON_MAC`:
  `ZERON_MAC='cfg(macos)' cargo check -p zeron-engine`. A `--test <file>` that
  is Unix-only stays here by itself. The other uses of `ZERON_MAC` are a
  test that needs an environment variable (none are carried over), one that
  writes files you want back (they stay on the PC), and a `apps/zgx` Rust test
  that fails there with `no state named`: Windows spells those names with
  backslashes, so most of `split_tests` and `plugins::examples_tests` prove
  nothing on the PC. "The PC is busy" is not a reason.
- The Luau UI suite: `scripts/pc-run.sh ui [regex on test file names]`, about
  7 min whole. It says what a screen does, not how it looks or moves: those
  proofs stay in a Dev app on the Mac.
- After a failed test run the PC says which failures are new;
  `scripts/pc-known-failures.txt` lists what always fails there. Rerun a new
  one once, then on the Mac, before calling it a regression.
- When the PC is off, the command runs in the Mac's turn by itself. Exit 75
  from the PC means its D: drive is short of space: tell Reina.
- One simulator at a time: booting a second waits until the first is shut down
  or unused for 10 min, and then it is shut down for you. Name it by id in
  `-destination` (`id=<udid>`), and shut yours down when done:
  `xcrun simctl shutdown <udid>`.
- `run_on_device` (device `REINAMACCREDYPC`) stays for other commands on the
  PC. It syncs the chat's own folder, not a worktree, and the PC scripts it
  runs (`./scripts/pc-cargo.ps1`, `./scripts/pc-zgx-ui.ps1`) take the same turn.

## Finishing a worktree: hand the branch to "Build & merge"

One thread, titled `Build & merge`, runs the whole suites and merges for every
thread, several branches at a time (Reina, 2026-12-23, on trial). Everyone else:

1. Commit in your worktree. Run `cargo check` and the filtered tests of what you
   changed. Never a whole suite: no unfiltered `cargo test` in `apps/zgx` or on
   `zeron-engine`, no `scripts/pc-run.sh ui` without a file filter.
2. Hand it in: find the thread by its title with `list_threads` and send it a
   message (`send_message_to_thread` with `peer: true`; Reina approved it for
   this) with the branch and commit, what Reina asked for in her words, the
   checks you ran, screenshots of anything visible, and whether iOS, Android or
   macOS-only code changed. Then end your turn: its answer wakes you.
3. Returned: fix it in the same worktree and hand it in again.
4. Merged: `git worktree remove --force .maestro/worktree/<slug>` and
   `git branch -d <branch>`. Quit your Dev app and move its
   `ZERON_DEV_ROOT` folder to `~/.Trash` (the dcg guard blocks recursive
   deletes; `mv` is the sanctioned path). A worktree Zeron made for your
   chat (under `~/.zeron/worktrees/`) stays, with its branch: Zeron
   recreates it at the chat's next turn if it is gone, and its cleanup is
   Reina's call. Report the merge commit, and that the running app still
   carries the old code until Reina rebuilds.

A commit made straight on `main` needs no branch: run its filtered tests and
send its hash the same way. It is tested with the next batch.

If no such thread exists, tell Reina instead of merging.

### The gate, run by "Build & merge" alone

1. In `.maestro/worktree/batch`, on a branch `batch/<date>-<n>` cut from
   `main`, merge every branch handed in (`git merge --no-ff --no-edit`).
2. Run once, on that batch, the suites its changes can affect: the filtered
   tests of the changed modules, `cargo test --no-fail-fast` in `apps/zgx`,
   `scripts/pc-run.sh ui`. On this Mac, what the PC cannot compile:
   `ZERON_MAC='merge gate' cargo check -p <crate>` for each changed crate, the
   changed Unix-only test files, and iOS when it changed. Run them as separate
   commands, not as one script inside `lockf` or `scripts/heavy`, which would
   hold the Mac while the PC works.
3. Red: rerun the failed test once, then find the branch it comes from. Fix a
   conflict, a compile error or a test that pins the old words yourself; send a
   fault in the logic back to its thread with the log, and go on without it.
4. Something visible changed: build the app once, compare it with what Reina
   asked for, show her, and merge after her yes. Nothing visible: merge.
5. In the main checkout, compare `git status --short` with the files of the
   batch. An overlap means a peer is mid-edit: ask that peer, never overwrite.
   Otherwise `git merge --ff-only batch/<date>-<n>`. If `main` moved meanwhile,
   merge it into the batch and rerun only what the new commits touch.
6. Tell each thread merged or returned, and Reina once for the whole batch.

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
- Run `scripts/gc-target.sh` before a build on this Mac, in the
  main checkout or a worktree. It `cargo clean -p`s each workspace crate whose
  artifacts passed 8G, so stale codegen stops piling up while third-party
  deps stay built. It waits on cargo's lock, so a peer's build is safe.
- Never `cargo fmt --all` or `cargo fmt -p`; format only files you changed,
  each through stdin: `rustfmt --edition 2024 < f > f.tmp && mv f.tmp f`.
  `rustfmt <path>` also rewrites the file's `mod` children (`shell.rs`,
  `crates/engine/src/lib.rs`,
  `crates/engine/src/computer/mod.rs` and any other file with `mod x;`).
