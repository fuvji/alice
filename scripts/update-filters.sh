#!/usr/bin/env bash
# Refresh the bundled host rules from public list sources.
#
# This is the only outbound request Alice's tooling makes, it is manual, and it
# sends no identifier. Output is merged under a generated marker so hand-written
# rules survive.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="$ROOT/crates/alice-core/assets/blocklist.txt"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

SOURCES=(
  "https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts"
  "https://easylist.to/easylist/easyprivacy.txt"
)

echo "fetching ${#SOURCES[@]} sources"
i=0
for url in "${SOURCES[@]}"; do
  i=$((i + 1))
  curl -fsSL --max-time 60 "$url" -o "$TMP/$i.txt" || echo "warning: $url failed"
done

extract() {
  # Hosts-file lines and EasyList host anchors only; path and wildcard rules are
  # intentionally dropped rather than widened.
  cat "$TMP"/*.txt 2>/dev/null |
    sed -e 's/\r$//' |
    awk '
      /^[[:space:]]*#/ { next }
      /^[[:space:]]*!/ { next }
      /^[[:space:]]*\[/ { next }
      /^@@/ { next }
      /^\|\|/ {
        s = substr($0, 3)
        sub(/\^.*$/, "", s)
        sub(/\$.*$/, "", s)
        if (s ~ /^[a-z0-9][a-z0-9.-]*\.[a-z]{2,}$/) print s
        next
      }
      /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+[[:space:]]+/ { print $2; next }
      /^[a-z0-9][a-z0-9.-]*\.[a-z]{2,}$/ { print }
    ' | tr 'A-Z' 'a-z' | sort -u
}

count="$(extract | wc -l)"
echo "extracted $count host rules"

{
  echo ""
  echo "! [ads]"
  echo "! generated $(date -u +%Y-%m-%dT%H:%M:%SZ) by scripts/update-filters.sh"
  extract | while read -r host; do
    [ -n "$host" ] && echo "||$host^"
  done
} > "$TMP/generated.txt"

# Replace a previous generated block, keep the hand-curated sections above it.
awk '
  /^! \[ads\]$/ && seen == 0 { next }
  /^! generated .* by scripts\/update-filters.sh$/ { skip = 1; next }
  skip && /^! / { skip = 0 }
  skip && /^\|\|/ { next }
  { print }
' "$TARGET" > "$TMP/head.txt"

cat "$TMP/head.txt" "$TMP/generated.txt" > "$TARGET"
echo "wrote $TARGET ($(wc -l < "$TARGET") lines)"
echo "run: scripts/build.sh test"
