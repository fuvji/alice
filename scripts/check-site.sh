#!/usr/bin/env bash
# Check the static website in site/: local assets only, one inline script,
# real preview images, local team pictures, the live demo and simulator hooks,
# a 1200 x 630 social card and bounded weight.
# Exit status is non-zero when a check fails.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

html="site/index.html"
fail() { echo "site asset check failed: $1"; exit 1; }

[ -s "$html" ] || fail "missing $html"
[ -s site/favicon.svg ] || fail "missing site/favicon.svg"
[ -s site/preview.png ] || fail "missing site/preview.png"
[ -s README.md ] || fail "missing README.md"

grep -q 'rel="icon" href="favicon.svg"' "$html" || fail "favicon link"
grep -q 'rel="canonical" href="https://fuvji.github.io/alice/"' "$html" || fail "canonical link"
grep -Eq 'Built by <a [^>]*href="https://github\.com/epufk"[^>]*>@epufk</a>' "$html" || fail "author credit"
grep -q 'property="og:image" content="https://fuvji.github.io/alice/preview.png"' "$html" || fail "og:image"
grep -q 'property="og:image:width" content="1200"' "$html" || fail "og:image:width"
grep -q 'property="og:image:height" content="630"' "$html" || fail "og:image:height"
grep -q 'property="og:image:type" content="image/png"' "$html" || fail "og:image:type"
grep -q 'property="og:locale" content="en_US"' "$html" || fail "og:locale"
grep -q 'property="og:image:alt"' "$html" || fail "og:image:alt"
grep -q 'name="twitter:card" content="summary_large_image"' "$html" || fail "twitter card"
grep -q 'name="twitter:image:alt"' "$html" || fail "twitter:image:alt"
# The social card must have the 1200 x 630 size written in its PNG header.
[ "$(od -An -tu1 -j16 -N8 site/preview.png | tr -s ' ' | sed 's/^ //;s/ $//')" = "0 0 4 176 0 0 2 118" ] || fail "social card PNG is not 1200x630"

# One inline script, no external scripts, stylesheets or fonts.
[ "$(grep -c '<script' "$html")" = "1" ] || fail "expected one inline script"
! grep -q '<script src' "$html" || fail "external script"
! grep -q 'rel="stylesheet"\|@font-face\|fonts\.googleapis\|fonts\.gstatic\|cdn\.' "$html" || fail "external style or font"
! grep -q 'type="range"' "$html" || fail "slider input"
! grep -q 'url(' "$html" || fail "css url()"
! grep -Eq 'font-weight:(300|400|500|600|700)' "$html" || fail "non-thin font weight"
grep -q 'font-weight:100' "$html" || fail "thin body font"
grep -q 'border-radius:999px' "$html" || fail "pill radius"
grep -q 'prefers-reduced-motion' "$html" || fail "reduced motion rule"

# Every image is a local file: preview slides under site/previews/ and team
# profile pictures under site/team/, and each one exists.
[ "$(grep -o 'src="' "$html" | wc -l | tr -d ' ')" = "$(grep -oE 'src="(previews|team)/' "$html" | wc -l | tr -d ' ')" ] || fail "non-local image source"
slides="$(grep -o 'src="previews/[^"]*"' "$html" | sed 's/src="//;s/"$//' | sort -u)"
count="$(printf '%s\n' "$slides" | grep -c .)"
[ "$count" -ge 6 ] || fail "expected at least 6 preview slides, found $count"
for img in $slides; do
  [ -s "site/$img" ] || fail "missing site/$img"
done
[ "$(find site/previews -maxdepth 1 -type f | wc -l | tr -d ' ')" = "$count" ] || fail "unused file in site/previews"
team="$(grep -o 'src="team/[^"]*"' "$html" | sed 's/src="//;s/"$//' | sort -u)"
team_count="$(printf '%s\n' "$team" | grep -c .)"
[ "$team_count" -ge 2 ] || fail "expected at least 2 team pictures, found $team_count"
for img in $team; do
  [ -s "site/$img" ] || fail "missing site/$img"
done
[ "$(find site/team -maxdepth 1 -type f | wc -l | tr -d ' ')" = "$team_count" ] || fail "unused file in site/team"
[ "$(find site -maxdepth 1 -type f | wc -l | tr -d ' ')" = "3" ] || fail "unexpected file in site/"
[ "$(find site -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')" = "2" ] || fail "unexpected folder in site/"

# Team section and interactive demos.
for needle in 'id="team"' 'src="team/fuvji.jpg"' 'src="team/epufk.svg"' 'class="pfp"' 'id="try-url"' 'id="try-after"' 'id="try-badges"' 'id="idle-demo"' 'data-idle="chat"' 'id="idle-badge"'; do
  grep -q "$needle" "$html" || fail "page feature: $needle"
done
grep -q 'EcoQoS' "$html" || fail "energy copy"

# Slideshow controls and accessible structure.
for needle in 'class="showcase"' 'aria-roledescription="carousel"' 'id="track"' 'id="dots"' 'id="prev"' 'id="next"' 'id="play"' 'id="slide-tag"' 'id="slide-cap"' 'id="slide-count"' 'id="slide-status"'; do
  grep -q "$needle" "$html" || fail "slideshow markup: $needle"
done

# The README shows the previews.
grep -q 'site/previews/newtab.png' README.md || fail "README preview table"

# Weight caps.
bytes="$(wc -c < "$html" | tr -d ' ')"
[ "$bytes" -le 60000 ] || fail "index.html is $bytes bytes (cap 60000)"
total="$(du -sb site | cut -f1)"
[ "$total" -le 1600000 ] || fail "site is $total bytes (cap 1600000)"
card="$(wc -c < site/preview.png | tr -d ' ')"
echo "site ok: $bytes-byte page, $count previews, $team_count team pictures, $card-byte social card, $total bytes total, local assets only"
