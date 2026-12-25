#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
known="$root/scripts/ci/zgx-known-failures.txt"

listed() { sed -n "s/^$1: //p" "$known"; }

# `zgx test` runs one test at a time, so this runs the files in $2 processes, each in its own copy of ui.
ui_shards() {
  local zgx="$1" shards="$2" log="$3" run n i=0 file code crashed=0 pids=()
  run="$(mktemp -d)"
  for ((n = 0; n < shards; n++)); do
    mkdir "$run/$n"
    cp -R ui "$run/$n/ui"
    find "$run/$n/ui" -name '*.test.luau' -delete
  done
  while IFS= read -r file; do
    cp "$file" "$run/$((i % shards))/$file"
    i=$((i + 1))
  done < <(find ui -name '*.test.luau' -exec grep -c '^test(' {} + | sort -t: -k2,2nr -k1,1 | cut -d: -f1)
  for ((n = 0; n < shards; n++)); do
    (cd "$run/$n" && exec "$zgx" test ui) >"$run/$n.log" 2>&1 &
    pids+=($!)
  done
  for ((n = 0; n < shards; n++)); do
    code=0
    wait "${pids[$n]}" || code=$?
    tee -a "$log" <"$run/$n.log" | grep -vE '^warning: Luau was built with its asserts' || true
    if [ "$code" -ne 0 ] && ! grep -q '^FAIL ' "$run/$n.log"; then
      echo "::error::zgx test ui process $n exited $code with no test failure to show for it"
      crashed=1
    fi
  done
  rm -rf "$run"
  [ "$crashed" -eq 0 ] || exit 1
}

case "${1:-}" in
  rust)
    skips=()
    while IFS= read -r name; do skips+=(--skip "$name"); done < <(listed rust)
    cd "$root/apps/zgx"
    exec cargo test --locked --bin zeron-zgx -- --exact ${skips[@]+"${skips[@]}"}
    ;;
  tests)
    skips=()
    while IFS= read -r name; do skips+=(--skip "$name"); done < <(listed tests)
    cd "$root/apps/zgx"
    exec cargo test --locked --no-fail-fast --test '*' -- --exact ${skips[@]+"${skips[@]}"}
    ;;
  ui)
    zgx="${2:-zgx}"
    run=()
    if [ "$(uname)" = Darwin ] && [ -z "${CI:-}" ]; then
      # On Reina's Mac the suite runs on the PC, or in the Mac's turn when the PC is off or ZERON_MAC says why.
      if [ -z "${ZERON_MAC:-}" ]; then
        code=0
        "$root/scripts/pc-run.sh" ui || code=$?
        [ "$code" -eq 69 ] || exit "$code"
      fi
      run=("$root/scripts/heavy")
    fi
    log="$(mktemp)"
    cd "$root/apps/zgx"
    status=0
    if [ "${ZGX_UI_SHARDS:-1}" -gt 1 ]; then
      ui_shards "$zgx" "$ZGX_UI_SHARDS" "$log"
    else
      ${run[@]+"${run[@]}"} "$zgx" test ui 2>&1 | tee "$log" | grep -vE '^warning: Luau was built with its asserts' || status=$?
    fi
    failed="$(sed -n 's/^FAIL \(.*\) ([^()]*)$/\1/p' "$log" | sort -u)"
    expected="$(listed luau | sort -u)"
    new="$(comm -23 <(printf '%s\n' "$failed") <(printf '%s\n' "$expected") | sed '/^$/d')"
    fixed="$(comm -13 <(printf '%s\n' "$failed") <(printf '%s\n' "$expected") | sed '/^$/d')"
    ran="$(grep -cE '^(ok|FAIL) ' "$log" || true)"
    echo "zgx test ui: $ran tests, $(printf '%s' "$failed" | grep -c . || true) failed"
    if [ -n "$fixed" ]; then
      echo "::notice::known zgx UI failures that passed (delete them from scripts/ci/zgx-known-failures.txt):"
      printf '  %s\n' "$fixed"
    fi
    if [ -n "$new" ]; then
      echo "::error::zgx UI tests that failed and aren't known failures:"
      printf '  %s\n' "$new"
      exit 1
    fi
    if [ "$ran" -eq 0 ] || { [ "$status" -ne 0 ] && [ -z "$failed" ]; }; then
      echo "::error::zgx test ui exited $status with no test failures to show for it"
      exit 1
    fi
    ;;
  *)
    echo "usage: $0 rust | tests | ui [zgx]" >&2
    exit 2
    ;;
esac
