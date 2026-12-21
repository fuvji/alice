#!/usr/bin/env bash
# Refresh the bundled rules from the lists uBlock Origin itself consumes.
#
# This is the only outbound request Alice's tooling makes, it is manual, and it
# sends no identifier. Hand-written rules above the generated marker survive
# every update. Output is compiled into alice-core, because WebView2 cannot load
# a browser extension: host rules block requests before a socket opens, and
# site-scoped cosmetic rules hide cookie notices and paywall overlays.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="$ROOT/crates/alice-core/assets/blocklist.txt"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

UASSETS="https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters"

# Host rules: uBlock Origin's filters, privacy, badware and resource-abuse,
# plus EasyPrivacy. EasyList's ad-server set lives in the ADS group so the
# engine can label ad hosts separately from trackers.
TRACKERS=(
  "$UASSETS/filters.txt"
  "$UASSETS/privacy.txt"
  "$UASSETS/badware.txt"
  "$UASSETS/resource-abuse.txt"
  "https://easylist.to/easylist/easyprivacy.txt"
)

ADS=(
  "https://easylist.to/easylist/easylist.txt"
)

# Cosmetic rules: uBO's own filter list plus the two annoyances lists. Only
# plain-CSS domain-scoped selectors are extracted; scriptlets and procedural
# operators are skipped instead of being widened or injected broken.
COSMETIC=(
  "$UASSETS/filters.txt"
  "$UASSETS/annoyances-cookies.txt"
  "$UASSETS/annoyances-others.txt"
)

fetch() {
  local dir="$1"
  shift
  mkdir -p "$dir"
  local i=0
  for url in "$@"; do
    i=$((i + 1))
    echo "  $url"
    curl -fsSL --max-time 90 "$url" -o "$dir/$i.txt" || echo "  warning: $url failed"
  done
}

extract_hosts() {
  # Hosts-file lines and `||host^` anchors. A rule with options is kept only
  # when every option leaves the host scope intact: importance (`important`),
  # request party (`third-party`, `3p`, `strict3p`) or whole-page scope (`all`,
  # `doc`, `document`). Rules scoped by resource type (`$script`, `$image`),
  # domain, path, redirect, CSP or removeparam, and `@@` exceptions, are
  # dropped rather than widened: uBO keeps those narrow, and turning them into
  # global host blocks would break pages uBO keeps working.
  cat "$1"/*.txt 2>/dev/null |
    sed -e 's/\r$//' |
    awk '
      /^[[:space:]]*#/ { next }
      /^[[:space:]]*!/ { next }
      /^[[:space:]]*\[/ { next }
      /^@@/ { next }
      /^\|\|/ {
        s = substr($0, 3)
        host = s
        opt = ""
        if (match(s, /[\^\/$]/)) {
          host = substr(s, 1, RSTART - 1)
          opt = substr(s, RSTART)
        }
        if (host !~ /^[a-z0-9][a-z0-9.-]*\.[a-z]{2,}$/) next
        if (opt == "" || opt == "^") { print host; next }
        if (opt ~ /^\^?\$/) {
          o = opt
          sub(/^\^?\$/, "", o)
          n = split(o, a, ",")
          ok = 1
          for (i = 1; i <= n; i++) {
            if (a[i] !~ /^(all|doc|document|important|third-party|3p|strict3p)$/) ok = 0
          }
          if (ok) print host
        }
        next
      }
      /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+[[:space:]]+/ { print $2; next }
      /^[a-z0-9][a-z0-9.-]*\.[a-z]{2,}$/ { print }
    ' | tr 'A-Z' 'a-z' | sort -u
}

extract_cosmetic() {
  # `domain,domain##selector`, plain CSS only. Procedural operators such as
  # `:has-text(` need a script engine and are skipped; braces and `+js(`
  # scriptlets are refused so one list line can never break the stylesheet.
  cat "$1"/*.txt 2>/dev/null |
    sed -e 's/\r$//' |
    awk '
      function plain_host(h) {
        return h ~ /^[a-z0-9][a-z0-9_-]*(\.[a-z0-9_-]+)+$/
      }
      /^!/ { next }
      /^\[/ { next }
      /^@@/ { next }
      {
        i = index($0, "##")
        if (i <= 1) next
        domains = substr($0, 1, i - 1)
        sel = substr($0, i + 2)
        if (sel == "" || length(sel) > 200) next
        if (sel ~ /^[+^]/ || sel ~ /[{}]/ || sel ~ /-abp-/) next
        if (sel ~ /:(has-text|upward|xpath|style|remove|remove-attr|remove-class|matches-css|matches-css-before|matches-css-after|matches-attr|matches-path|matches-media|matches-prop|min-text-length|watch-attr|others|nth-ancestor|compiled|spath|shadow)\(/) next
        if (domains ~ /[~*:\/]/ || domains ~ /[A-Z]/) next
        n = split(domains, parts, ",")
        if (n > 6) next
        for (j = 1; j <= n; j++) if (!plain_host(parts[j])) next
        print $0
      }
    ' | sort -u
}

echo "fetching uBlock Origin and EasyList filter lists"
fetch "$TMP/trackers" "${TRACKERS[@]}"
fetch "$TMP/ads" "${ADS[@]}"
fetch "$TMP/cosmetic" "${COSMETIC[@]}"

extract_hosts "$TMP/trackers" > "$TMP/trackers.txt"
extract_hosts "$TMP/ads" > "$TMP/ads.txt"
echo "extracted $(wc -l < "$TMP/trackers.txt") tracker rules and $(wc -l < "$TMP/ads.txt") ad rules"

extract_cosmetic "$TMP/cosmetic" > "$TMP/cosmetic.txt"
echo "extracted $(wc -l < "$TMP/cosmetic.txt") site cosmetic rules"

# Keep every hand-curated section, drop an older generated block.
awk '/^! --- generated/{exit} {print}' "$TARGET" > "$TMP/head.txt"

# A hand rule already blocks every subdomain. Generated rules for a host under
# one are redundant and would only override its category, so drop them.
sed -n 's/^||\([a-z0-9._-]*\)\^.*$/\1/p' "$TMP/head.txt" | sort -u > "$TMP/hand.txt"
awk '
  NR == FNR { hand[$0] = 1; next }
  {
    h = $0
    while (1) {
      if (h in hand) { next }
      i = index(h, ".")
      if (!i) break
      h = substr(h, i + 1)
    }
    print
  }
' "$TMP/hand.txt" "$TMP/trackers.txt" > "$TMP/trackers-filtered.txt"
mv "$TMP/trackers-filtered.txt" "$TMP/trackers.txt"
awk '
  NR == FNR { hand[$0] = 1; next }
  {
    h = $0
    while (1) {
      if (h in hand) { next }
      i = index(h, ".")
      if (!i) break
      h = substr(h, i + 1)
    }
    print
  }
' "$TMP/hand.txt" "$TMP/ads.txt" > "$TMP/ads-filtered.txt"
mv "$TMP/ads-filtered.txt" "$TMP/ads.txt"
# A tracker rule already covers this host; keep the tracker label.
awk 'NR == FNR { seen[$0] = 1; next } !($0 in seen)' "$TMP/trackers.txt" "$TMP/ads.txt" > "$TMP/ads-final.txt"
mv "$TMP/ads-final.txt" "$TMP/ads.txt"
echo "kept $(wc -l < "$TMP/trackers.txt") tracker rules and $(wc -l < "$TMP/ads.txt") ad rules after deduplication"

{
  echo ""
  echo "! --- generated by scripts/update-filters.sh — do not edit below this line ---"
  echo "! uBlock Origin filters, EasyList and EasyPrivacy host rules; uBO cosmetic rules"
  echo "! generated $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "! [trackers]"
  # Hand-curated sections above win on duplicates because the engine keeps the
  # first category it sees for a host.
  sed 's/^/||/; s/$/^/' "$TMP/trackers.txt"
  echo "! [ads]"
  sed 's/^/||/; s/$/^/' "$TMP/ads.txt"
  echo "! [cosmetic-site]"
  cat "$TMP/cosmetic.txt"
} >> "$TMP/head.txt"

mv "$TMP/head.txt" "$TARGET"
echo "wrote $TARGET ($(wc -l < "$TARGET") lines, $(wc -c < "$TARGET") bytes)"
echo "run: scripts/build.sh test"
