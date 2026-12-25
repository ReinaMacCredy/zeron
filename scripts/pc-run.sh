#!/bin/bash
# Runs one command for this checkout on Reina's PC as if it ran here: sends the files as they are now
# (uncommitted ones included), waits for the PC's turn, prints its output and returns its exit code.
# Usage: scripts/pc-run.sh cargo <check|test|clippy ...> | ui [regex on test file names]
# (A ui run of at most 4 files has a line of its own and starts at once.)
# Exits 69 when the PC can't be reached, 75 when its disk is full. Files a command writes there stay there.
set -euo pipefail

# In braces, so bash has read all of it before it starts: the file may be replaced while a job waits.
{

HOST="${ZERON_PC:-pc}"
STORE=D:/zeron-pc
SCRIPTS="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# A worktree's scripts age, so the main checkout's run for all, as they do for cargo.
own="$SCRIPTS"
if [ -f "$SCRIPTS/../.git" ] && [ -z "${ZERON_PC_OWN_SCRIPTS:-}" ]; then
  main="$(sed -n 's/^gitdir: \(.*\)\/\.git\/.*/\1/p' "$SCRIPTS/../.git")/scripts"
  [ ! -x "$main/pc-run.sh" ] || SCRIPTS="$main"
fi
SSH=(-T -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=20 -o LogLevel=ERROR)
root="$(git rev-parse --show-toplevel)"
prefix="$(git rev-parse --show-prefix)"
slug="$(basename "$root")"

address="$(ssh -T -G "$HOST" 2>/dev/null | sed -n 's/^hostname //p')"
reach() { nc -z -G 5 "$address" 22 2>/dev/null || nc -z -G 10 "$address" 22 2>/dev/null; }
reach || exit 69

tmp="$(mktemp -d)"
out="refs/zeron-pc-out/$$"
sent="$(git rev-parse --path-format=absolute --git-common-dir)/zeron-pc"
mkdir -p "$sent"
trap 'git update-ref -d "$out" 2>/dev/null || true; rm -rf "$tmp"' EXIT
# Stopping this command stops the PC's half: that ends when its ssh does.
trap 'kill "${ssh:-}" 2>/dev/null; exit 143' TERM INT HUP

# The files as a commit of no history, the same commit for the same files.
cp "$(git rev-parse --git-path index)" "$tmp/index"
export GIT_AUTHOR_NAME=zeron GIT_AUTHOR_EMAIL=zeron@localhost GIT_AUTHOR_DATE='2026-01-01T00:00:00Z'
export GIT_COMMITTER_NAME=zeron GIT_COMMITTER_EMAIL=zeron@localhost GIT_COMMITTER_DATE='2026-01-01T00:00:00Z'
(cd "$root" && GIT_INDEX_FILE="$tmp/index" git add -A)
tree="$(GIT_INDEX_FILE="$tmp/index" git write-tree)"
snap="$(git commit-tree "$tree" -m "$slug")"
git update-ref "$out" "$snap"

args="$(printf '%s\0' "$@" | base64 | tr -d '\n')"

send() { # $sent names the last snapshot the PC got from each checkout: only what they lack goes
  local job="$tmp/$1" have=() code=0
  mkdir "$job"
  cp "$SCRIPTS"/pc-*.ps1 "$SCRIPTS/pc-rustc.rs" "$job/"
  sort -u "$SCRIPTS/pc-known-failures.txt" "$own/pc-known-failures.txt" >"$job/pc-known-failures.txt"
  [ "$2" = all ] || while read -r old; do
    ! git cat-file -e "$old" 2>/dev/null || have+=("$old")
  done < <(cat "$sent"/* 2>/dev/null | sort -u)
  case " ${have[*]-} " in
    *" $snap "*) ;;
    *) # Not `git bundle create`: between commits without history it leaves nothing out, --shallow does.
      {
        printf '# v2 git bundle\n'
        printf '%s\n' ${have[@]+"${have[@]/#/-}"} "$snap $out" ''
        printf '%s\n' ${have[@]+"${have[@]/#/^}"} "$snap" | git pack-objects -q --revs --thin --shallow --stdout
      } >"$job/snap.bundle" ;;
  esac
  if ! scp -qr "${SSH[@]}" "$job" "$HOST:$STORE/in/$1"; then
    ssh "${SSH[@]}" "$HOST" 'echo on' >/dev/null || return 69
    echo "[pc] the PC is on but the files could not be copied to its D: drive, likely full: tell Reina" >&2
    return 75
  fi
  ssh "${SSH[@]}" "$HOST" "pwsh -NoProfile -File $STORE/in/$1/pc-job.ps1 -Slug $slug -Snap $snap -Dir ./$prefix -Args64 $args ${last:+-Since $came -Before $last}" &
  ssh=$!
  wait "$ssh" || code=$?
  case "$code" in 90) ;; 255) last="$1" ;; *) echo "$snap" >"$sent/$slug" ;; esac
  return "$code"
}

attempt() {
  code=0
  send "$1" new || code=$?
  [ "$code" -eq 90 ] || return 0
  code=0
  send "$1-all" all || code=$?
}

echo "[pc] $slug on the PC (Windows): cfg(unix) and cfg(macos) code is not compiled there; environment variables are not carried" >&2
came="$(date +%s)"
id="$slug-$came-$$"
last=''
attempt "$id"
# 255 is ssh's own: the connection broke, and the PC's half ends with it. After 10 min without an answer the job
# fails: a PC that goes off must not move everything that waits there to the Mac.
for again in 1 2 3; do
  [ "$code" -eq 255 ] || break
  echo "[pc] the connection broke: sent again when the PC answers, in its old place ($again of 3)" >&2
  limit="$((SECONDS + 600))"
  # (Uneven, since every waiting job lost its connection at once and sshd refuses a crowd.)
  while sleep "$((3 + RANDOM % 15))"; do
    reach && break
    [ "$SECONDS" -lt "$limit" ] || exit 255
  done
  attempt "$id-again$again"
  [ "$code" -ne 69 ] || code=255
done
exit "$code"
}
