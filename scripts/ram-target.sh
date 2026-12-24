#!/usr/bin/env bash
# Mount the RAM disk worktree targets live on, recreate the directories their
# target symlinks point to, drop the ones idle over a day or left by a removed
# worktree, and print the mount point.
# Usage: scripts/ram-target.sh [GB, default 16] | --path | --room <folder>
# --room makes 8G free for a build in that folder: it empties other worktrees'
# targets, the longest unused first. Only the job whose turn it is on this Mac
# may call it, since nothing else builds there then.

set -euo pipefail
shopt -s nullglob

NAME=ZeronBuild
MOUNT="/Volumes/$NAME"
if [ "${1:-}" = --path ]; then
  echo "$MOUNT"
  exit 0
fi
if [ "${1:-}" = --room ]; then
  MOUNT="${ZERON_RAM_MOUNT:-$MOUNT}"
  for own in "$MOUNT"/*/ ''; do
    own="$(basename "$own")"
    case "$2/" in */"$own"/*) break ;; esac
  done
  [ -n "$own" ] || exit 0 # it builds elsewhere
  free() { df -k "$MOUNT" | awk 'NR == 2 { print int($4 / 1048576) }'; }
  used() { find "$1" -maxdepth 4 -name deps -exec stat -f %m {} + 2>/dev/null | sort -rn | sed -n 1p; }
  [ "$(free)" -lt 8 ] || exit 0
  for dir in "$MOUNT"/*/; do echo "$(used "$dir") $(basename "$dir")"; done | sort -n | while read -r at slug; do
    [ "$(free)" -lt 8 ] || break
    [ -n "$slug" ] && [ "$slug" != "$own" ] || continue # (no slug: never built)
    # A program started from there, such as a Dev app, may be started again.
    ! pgrep -qf "$MOUNT/$slug/|/$slug/(apps/zgx/)?target/" || continue
    rm -rf "$MOUNT/$slug"/*/*/
    echo "ram: emptied $slug's targets for room" >&2
  done
  exit 0
fi
GB="${1:-${ZERON_RAM_GB:-16}}"
SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LOCK="${TMPDIR:-/tmp}/zeron-ram-target.lock"

until mkdir "$LOCK" 2>/dev/null; do sleep 0.2; done
trap 'rmdir "$LOCK"' EXIT

if ! mount | grep -q " on $MOUNT "; then
  dev="$(hdiutil attach -nomount "ram://$((GB * 2097152))" | awk '{print $1}')"
  diskutil erasevolume APFS "$NAME" "$dev" >/dev/null
  touch "$MOUNT/.metadata_never_index"
  echo "ram: mounted ${GB}G at $MOUNT" >&2
fi

live=()
while IFS= read -r worktree; do
  # (A worktree that builds there through CARGO_TARGET_DIR, with no link, still owns its folder.)
  live+=("$MOUNT/$(basename "$worktree")")
  for rel in target apps/zgx/target; do
    link="$worktree/$rel"
    [ -L "$link" ] || continue
    dest="$(readlink "$link")"
    case "$dest" in "$MOUNT"/?*/?*) ;; *) continue ;; esac
    live+=("$(dirname "$dest")")
    if [ -d "$dest" ] && [ -z "$(find "$dest" -maxdepth 3 -mtime -1 -print -quit)" ]; then
      rm -rf "$dest"
      echo "ram: $dest idle over a day; emptied" >&2
    fi
    if [ ! -d "$dest" ]; then
      mkdir -p "$dest"
      # cargo writes this tag only when it creates target/ itself, and `cargo clean` refuses a target without it.
      printf '%s\n' 'Signature: 8a477f597d28d172789f06886806bc55' \
        '# This file is a cache directory tag created by cargo.' >"$dest/CACHEDIR.TAG"
    fi
  done
done < <(git -C "$SCRIPTS" worktree list --porcelain | sed -n 's/^worktree //p' | sed 1d)

for dir in "$MOUNT"/*/; do
  dir="${dir%/}"
  case " ${live[*]-} " in *" $dir "*) continue ;; esac
  rm -rf "$dir"
  echo "ram: $dir has no worktree; removed" >&2
done

echo "$MOUNT"
