#!/usr/bin/env bash
# Build the vendored cua-driver with its pinned toolchain.
# Usage: scripts/build-cua-driver.sh [output-path]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/vendor/cua-driver"
TOOLCHAIN="1.97.1"
case "$(uname -m)" in
  arm64) TARGET="aarch64-apple-darwin" ;;
  x86_64) TARGET="x86_64-apple-darwin" ;;
  *) echo "cua-driver: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
OUT="${1:-$ROOT/target/cua-driver/cua-driver}"
TARGET_DIR="${CUA_DRIVER_TARGET_DIR:-$ROOT/target/cua-driver-build}"

# `rustup run` never auto-installs; `toolchain install` always hits the network.
if ! rustup target list --installed --toolchain "$TOOLCHAIN" 2>/dev/null | grep -qx "$TARGET"; then
  rustup toolchain install "$TOOLCHAIN" --profile minimal --target "$TARGET" >&2
fi

# Homebrew cargo shadows the rustup proxy on some machines; go through rustup
# explicitly and assert the compiler, or the pin is silently ignored.
found="$(rustup run "$TOOLCHAIN" rustc --version)"
case "$found" in
  "rustc $TOOLCHAIN "*) ;;
  *) echo "cua-driver needs rustc $TOOLCHAIN, found: $found" >&2; exit 1 ;;
esac

# `rustup run` only puts the toolchain on PATH, and cargo still takes a rustc it
# finds there first (Homebrew's), so name the pinned one.
RUSTC="$(rustup which --toolchain "$TOOLCHAIN" rustc)"
export RUSTC
export CUA_DRIVER_RS_TELEMETRY_ENABLED=0

(cd "$SRC" && rustup run "$TOOLCHAIN" cargo build --release --locked \
  --target-dir "$TARGET_DIR" --target "$TARGET" -p cua-driver)

mkdir -p "$(dirname "$OUT")"
# Content copy, not clonefile: a cloned file keeps com.apple.provenance and
# Gatekeeper kills it at exec.
cat "$TARGET_DIR/$TARGET/release/cua-driver" > "$OUT"
chmod 755 "$OUT"
echo "$OUT"
