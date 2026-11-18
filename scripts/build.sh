#!/usr/bin/env bash
# Build Alice for the host platform.
#
# On x86_64-pc-windows-gnu, rustc's `raw-dylib` support needs `dlltool`, which
# rustup keeps in the toolchain's self-contained directory but does not put on
# PATH. This wrapper adds it without touching the system.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SYSROOT="$(rustc --print sysroot)"
SELF_CONTAINED="$SYSROOT/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained"
if [ -d "$SELF_CONTAINED" ]; then
  export PATH="$SELF_CONTAINED:$PATH"
fi

MODE="${1:-release}"
case "$MODE" in
  debug)   cargo build --workspace ;;
  release) cargo build --workspace --release ;;
  test)    cargo test --workspace --release ;;
  bench)   cargo run --release -p alice-core --bin alice-bench ;;
  *)       echo "usage: scripts/build.sh [debug|release|test|bench]" >&2; exit 2 ;;
esac
