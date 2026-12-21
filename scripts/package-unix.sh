#!/usr/bin/env bash
# Stage a Linux or macOS archive for the GitHub release.
# Usage: package-unix.sh <linux|macos> <x86_64|arm64> <binary> [output-dir]
set -euo pipefail

OS="${1:?linux or macos}"
ARCH="${2:?x86_64 or arm64}"
BIN="${3:?path to the alice binary}"
OUT="${4:-dist}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [ ! -f "$BIN" ]; then
  echo "missing binary: $BIN" >&2
  exit 1
fi
mkdir -p "$OUT"
OUT_ABS="$(cd "$OUT" && pwd)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp "$BIN" "$STAGE/alice"
cp "$ROOT/LICENSE" "$ROOT/README.md" "$STAGE/"

case "$OS:$ARCH" in
  linux:x86_64 | linux:amd64)
    NAME="Alice-Linux-x86_64.tar.gz"
    tar -czf "$OUT/$NAME" -C "$STAGE" alice LICENSE README.md
    ;;
  linux:arm64 | linux:aarch64)
    NAME="Alice-Linux-arm64.tar.gz"
    tar -czf "$OUT/$NAME" -C "$STAGE" alice LICENSE README.md
    ;;
  macos:x86_64 | macos:x64)
    NAME="Alice-macOS-x64.zip"
    (cd "$STAGE" && zip -qry "$OUT_ABS/$NAME" alice LICENSE README.md)
    ;;
  macos:arm64 | macos:aarch64)
    NAME="Alice-macOS-arm64.zip"
    (cd "$STAGE" && zip -qry "$OUT_ABS/$NAME" alice LICENSE README.md)
    ;;
  *)
    echo "unknown target: $OS $ARCH" >&2
    exit 2
    ;;
esac
echo "packaged $OUT/$NAME ($(wc -c < "$OUT/$NAME") bytes)"
