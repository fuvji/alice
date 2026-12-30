#!/usr/bin/env bash
# Full local scan: build, test, in-app checks, benchmarks, rest/wake proof, live-site probe.
# Exit status is non-zero if any stage fails.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SYSROOT="$(rustc --print sysroot)"
SELF_CONTAINED="$SYSROOT/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained"
if [ -d "$SELF_CONTAINED" ]; then
  export PATH="$SELF_CONTAINED:$PATH"
fi

echo "== tests =="
cargo test --workspace

echo
echo "== release build =="
cargo build --release --workspace

echo
echo
 echo "== YouTube ad script =="
 if [ -n "${FREEBUFF_BUN:-}" ] && [ -x "$FREEBUFF_BUN" ]; then
   "$FREEBUFF_BUN" scripts/test-youtube-js.mjs
 elif command -v node >/dev/null 2>&1; then
   node scripts/test-youtube-js.mjs
 else
   echo "skipped: Bun or Node is required for the YouTube script harness"
 fi

echo
echo "== AniWorld cinema script =="
 if [ -n "${FREEBUFF_BUN:-}" ] && [ -x "$FREEBUFF_BUN" ]; then
   "$FREEBUFF_BUN" scripts/test-aniworld-cinema.mjs
 elif command -v node >/dev/null 2>&1; then
   node scripts/test-aniworld-cinema.mjs
 else
   echo "skipped: Bun or Node is required for the AniWorld cinema script harness"
 fi

echo
echo "== app icon resource =="
 if [ -n "${FREEBUFF_BUN:-}" ] && [ -x "$FREEBUFF_BUN" ]; then
   "$FREEBUFF_BUN" scripts/test-icon-resource.mjs
 elif command -v node >/dev/null 2>&1; then
   node scripts/test-icon-resource.mjs
 else
   echo "skipped: Bun or Node is required for the icon resource harness"
 fi

echo
echo "== in-app self-check =="
./target/release/alice --self-check

echo
echo "== filter database =="
./target/release/alice --stats

echo
echo "== policy audit sample =="
./target/release/alice --audit "http://shop.example/checkout?utm_source=mail&fbclid=x&id=7"

echo
echo "== engine benchmarks =="
cargo run --release -p alice-core --bin alice-bench

echo
echo "== rest/wake proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-rest-wake.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== media hold proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-media-hold.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== background video and WebRTC hold proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-media-background.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== cross-origin frame capture proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-frame-capture.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== late capture hold proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-late-capture.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== bookmark edit proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-bookmark-edit.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== bookmark drag proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-bookmark-drag.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== download save proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-downloads.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== image save proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-image-save.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== chat moderate idle proof =="
if command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/test-chat-idle.ps1
else
  echo "skipped: Windows PowerShell and an interactive desktop are required"
fi

echo
echo "== Unix desktop compile checks =="
if command -v rustc >/dev/null 2>&1; then
  for target in x86_64-unknown-linux-gnu x86_64-apple-darwin; do
    libdir="$(rustc --print target-libdir --target "$target" 2>/dev/null || true)"
    if [ -n "$libdir" ] && [ -d "$libdir" ] && ls "$libdir"/libstd-*.rlib >/dev/null 2>&1; then
      echo "check $target"
      cargo check -p alice --target "$target"
    else
      echo "skipped: $target standard library is not installed"
    fi
  done
fi
bash -n scripts/package-unix.sh

echo
echo "== site assets =="
bash scripts/check-site.sh

echo
echo "== live site =="
if command -v curl >/dev/null 2>&1; then
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 20 https://fuvji.github.io/alice/)"
  echo "https://fuvji.github.io/alice/ -> $code"
  [ "$code" = "200" ] || { echo "site probe failed"; exit 1; }
fi

echo
echo "scan complete"
