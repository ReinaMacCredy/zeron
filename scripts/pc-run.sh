#!/bin/bash
# Runs one command for this checkout on Reina's PC as if it ran here: sends the files as they are now
# (uncommitted ones included), waits for the PC's turn, prints its output and returns its exit code.
# Usage: scripts/pc-run.sh cargo <check|test|clippy ...> | ui [regex on test file names]
# Exits 69 when the PC can't be reached. Files a command writes there stay there.
set -euo pipefail

HOST="${ZERON_PC:-pc}"
STORE=D:/zeron-pc
SCRIPTS="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
SSH=(-T -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=20 -o LogLevel=ERROR)
root="$(git rev-parse --show-toplevel)"
prefix="$(git rev-parse --show-prefix)"
slug="$(basename "$root")"

address="$(ssh -T -G "$HOST" 2>/dev/null | sed -n 's/^hostname //p')"
nc -z -G 5 "$address" 22 2>/dev/null || nc -z -G 10 "$address" 22 2>/dev/null || exit 69

tmp="$(mktemp -d)"
out="refs/zeron-pc-out/$$"
sent="$(git rev-parse --path-format=absolute --git-common-dir)/zeron-pc"
mkdir -p "$sent"
trap 'git update-ref -d "$out" 2>/dev/null || true; rm -rf "$tmp"' EXIT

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
  cp "$SCRIPTS"/pc-*.ps1 "$SCRIPTS/pc-known-failures.txt" "$job/"
  [ "$2" = all ] || while read -r old; do
    ! git cat-file -e "$old" 2>/dev/null || have+=("^$old")
  done < <(cat "$sent"/* 2>/dev/null | sort -u)
  case " ${have[*]-} " in
    *" ^$snap "*) ;;
    *) git bundle create -q "$job/snap.bundle" "$out" ${have[@]+"${have[@]}"} ;;
  esac
  scp -qr "${SSH[@]}" "$job" "$HOST:$STORE/in/$1" || return 69
  ssh "${SSH[@]}" "$HOST" "pwsh -NoProfile -File $STORE/in/$1/pc-job.ps1 -Slug $slug -Snap $snap -Dir ./$prefix -Args64 $args" || code=$?
  [ "$code" -eq 90 ] || echo "$snap" >"$sent/$slug"
  return "$code"
}

echo "[pc] $slug on the PC (Windows): cfg(unix) and cfg(macos) code is not compiled there; environment variables are not carried" >&2
id="$slug-$(date +%s)-$$"
code=0
send "$id" new || code=$?
if [ "$code" -eq 90 ]; then
  code=0
  send "$id-all" all || code=$?
fi
exit "$code"
