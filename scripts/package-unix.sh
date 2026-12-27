#!/usr/bin/env bash
# Stage a Linux or macOS archive for the GitHub release.
# Usage: package-unix.sh <linux|macos> <x86_64|arm64> <binary> [output-dir]
set -euo pipefail

OS="${1:?linux or macos}"
ARCH="${2:?x86_64 or arm64}"
BIN="${3:?path to the alice binary}"
OUT="${4:-dist}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)"

if [ ! -f "$BIN" ]; then
  echo "missing binary: $BIN" >&2
  exit 1
fi
mkdir -p "$OUT"
OUT_ABS="$(cd "$OUT" && pwd)"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp "$BIN" "$STAGE/alice"
chmod 755 "$STAGE/alice"
cp "$ROOT/LICENSE" "$ROOT/README.md" "$STAGE/"

case "$OS:$ARCH" in
  linux:x86_64 | linux:amd64)
    NAME="Alice-Linux-x86_64.tar.gz"
    ;;
  linux:arm64 | linux:aarch64)
    NAME="Alice-Linux-arm64.tar.gz"
    ;;
  macos:x86_64 | macos:x64)
    NAME="Alice-macOS-x64.zip"
    ;;
  macos:arm64 | macos:aarch64)
    NAME="Alice-macOS-arm64.zip"
    ;;
  *)
    echo "unknown target: $OS $ARCH" >&2
    exit 2
    ;;
esac

if [ "$OS" = "linux" ]; then
  cp "$ROOT/site/favicon.svg" "$STAGE/alice.svg"
  cat > "$STAGE/alice.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Alice
GenericName=Web Browser
Comment=Fast, quiet, private browser
Exec=alice %U
Icon=alice
Terminal=false
Categories=Network;WebBrowser;
MimeType=text/html;text/plain;x-scheme-handler/http;x-scheme-handler/https;
StartupWMClass=Alice
StartupNotify=true
EOF
  cat > "$STAGE/install.sh" <<'EOF'
#!/bin/sh
# Install Alice for the current user. Files go under ~/.local (or $PREFIX).
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
mkdir -p "$prefix/bin" "$prefix/share/applications" "$prefix/share/icons/hicolor/scalable/apps"
install -m 755 "$here/alice" "$prefix/bin/alice"
install -m 644 "$here/alice.desktop" "$prefix/share/applications/alice.desktop"
install -m 644 "$here/alice.svg" "$prefix/share/icons/hicolor/scalable/apps/alice.svg"
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi
echo "Alice installed: $prefix/bin/alice"
echo "Start it from your app menu or run: $prefix/bin/alice"
EOF
  chmod 755 "$STAGE/install.sh"
  tar -czf "$OUT/$NAME" -C "$STAGE" alice alice.desktop alice.svg install.sh LICENSE README.md
else
  APP="$STAGE/Alice.app/Contents"
  mkdir -p "$APP/MacOS" "$APP/Resources"
  mv "$STAGE/alice" "$APP/MacOS/alice"
  printf 'APPL????' > "$APP/PkgInfo"
  cat > "$APP/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>alice</string>
  <key>CFBundleIdentifier</key><string>io.github.fuvji.alice</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Alice</string>
  <key>CFBundleDisplayName</key><string>Alice</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoads</key><true/></dict>
</dict>
</plist>
EOF
  (cd "$STAGE" && zip -qry "$OUT_ABS/$NAME" Alice.app LICENSE README.md)
fi
echo "packaged $OUT/$NAME ($(wc -c < "$OUT/$NAME") bytes)"
