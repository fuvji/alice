# alice

**The quiet browser.** A Rust policy engine and a native browser window that
upgrades, strips and filters a request before it leaves the machine.

Live site: **the origin in [`origin.txt`](origin.txt)** — the platform URL today, `https://alice.computer` once it is registered and attached.
Engine: `alice-core 1.0.0` · codename **Aurora** · native window on Windows · portable engine and CLI on macOS, Linux and SteamOS

---

## What this is

Alice is built on one rule: a browser should not be a funnel. There is no
account, no sync, no telemetry, no ad network and no remote rule service.

The project has two halves:

| | |
| --- | --- |
| **`alice-core`** | A dependency-free Rust engine that parses URLs, resolves the omnibox, removes tracking parameters, blocks ad/tracker/telemetry hosts, shapes request headers, partitions storage and bounds the cache. |
| **`alice-app`** | The native app. Win32 owns the frame, tab strip, toolbar and address bar; one embedded WebView2 controller renders each tab. No Helium, Edge or Chrome window is launched. |
| **`alice`** | The command-line audit and self-check shell over the same engine. |

The split is the design. The privacy promise lives in a crate small enough to
read in one sitting, with an empty dependency tree, so there is nothing else to
trust.

## Status

Engine: complete, tested, benchmarked. 88 workspace tests pass, plus 14 in-app
checks and five live WebView2 proofs: header shaping (13 checks), traffic
filtering (4 checks), find-in-page (12 checks), tab suspend and resume (13
checks) and cosmetic-rule hiding (8 checks).

Native app: `alice-app.exe` is a Win32 browser window with a compact dark-only
tab strip, anti-aliased thin-line icons (no icon-font dependency), a rounded
address bar that highlights on focus and hands focus back to the page after a
search, rounded window corners, dark native popup menus and an always-on
bookmarks bar. Tabs open with **+** or `Ctrl+T`, close with the tab's **×**,
`Ctrl+W` or a middle-click, and switch by click, `Ctrl+Tab` or `Ctrl+Shift+Tab`.
Each tab owns a separate WebView2 controller and page view; inactive views are
hidden, placed on WebView2's low memory target and, after a short grace period,
suspended with `TrySuspend` so their scripts stop and their renderer memory is
released. A hidden tab sleeps after 30 s in a foreground window and 3 s in the
background. After 3 s minimized or in the background, or about 33–35 s of
user idle (a 30 s idle threshold plus the 3 s rest grace), Alice enters full
rest: every controller, including the active one, is hidden and suspended,
then resumed in place by window activation or native input; no timer polls
while resting. `Ctrl+Shift+T` reopens the last closed tab.

Right-click a bookmark chip to open it, copy its link, edit its title and
address in a dark dialog, or delete it; the edit is saved immediately. Every
bookmark, including chips that do not fit on the bar, also has Edit and Delete
buttons on the bookmarks page (`alice:bookmarks`). Right-click an unfocused
address bar for Undo, Cut, Copy, Paste, Delete and Select all; the bar focuses,
clears the hint and selects its text before the command runs. `Ctrl+A`
selects all, `Ctrl+L` or `Ctrl+K` focuses the bar, and Esc restores the current
address. The app opens on a local New Tab search page served by the selected
engine — DuckDuckGo by default, switchable with direct engine chips in Settings
to Brave, Startpage, Google or Bing. New Tab has no quick links; its search box
and the address bar resolve URLs, bare hosts, localhost, search queries and
local `!bangs` (`!gh`, `!w`, `!yt`, `!so`, `!npm`, `!crates`, `!mdn`, `!aw`,
`!osm`, `!g`, `!ddg`, `!b`, `!sp`, `!bing`) without a search round-trip.
Page-focused `Ctrl+L`, `Ctrl+R`, `Ctrl+T`, `Ctrl+Shift+T`, `Ctrl+W`, `Ctrl+F`
and tab cycling reach the app through WebView2's accelerator event. `Ctrl+F` (or ⋮ → Find in
page) opens a rounded find bar with match count, Enter/Shift+Enter stepping and
Esc to close. `scripts/test-find.ps1` drives that bar through its real listeners
and asserts open, count, next, previous and Esc. The app does not hand a URL to
another browser and does not reuse another vendor's chrome.

All WebView2 traffic shares one `Session`. An installed `WebResourceRequested`
filter sends every subresource through the engine before WebView2 fetches it,
shapes the headers WebView2 puts on the wire — `DNT: 1`, `Sec-GPC: 1`, every
`Sec-CH-*` client hint removed, and the `Referer` blanked on cross-site
requests — and injects the generic plus site-scoped cosmetic rules after each
document commits, so cookie notices and overlays are hidden on the sites whose
lists define them. Top-level `NavigationStarting` events run through the same
funnel. The WebView2 environment is created with hardened Chromium switches
that disable background networking and background mode, component updates and
background component extensions, crash upload, pings, field trials, sync,
domain reliability, client-side phishing detection, Privacy Sandbox APIs and
ad topics, attribution reporting, Edge's identity, shopping and on-ramp
features, and it refuses OS single sign-on. It also runs WebView2 in dark mode
and requests `en-US` language and accept headers. Runtime settings turn off web
messages, script dialogs, host objects, password autofill and SmartScreen
reputation lookups. The app has persistent **bookmarks** (☆ toolbar button or
`Ctrl+D`) shown on the always-on bookmarks bar under the toolbar — right-click a
chip to edit or delete it, or use Edit/Delete on the bookmarks page — a
**history** page (`Ctrl+H`), a native **⋮ menu** with protection toggles, zoom
and find-in-page, and a Helium-style Settings page with direct search-engine
chips, switches for ad blocking, HTTPS upgrade, tracking removal, referrer
policy, cookie-notice hiding (cosmetic CSS) and session erase, Clear history
and Wipe session cache actions, and zoom. Every
permission request — location, notifications, camera, microphone, clipboard,
sensors — is denied at the WebView2 boundary. A per-user mutex makes Alice
single-instance: a second launch restores the existing window instead of
starting a second engine. The site's arc-and-dot Alice mark is the window,
shortcut and taskbar icon, with no disc or plate behind it. Because this GNU toolchain
cannot link `windows-rs` (its `raw-dylib` path needs an assembler that rustup
does not ship), the WebView2 interfaces are declared directly in
[`crates/alice-app/src/webview2.rs`](crates/alice-app/src/webview2.rs), with
method order from Microsoft's `WebView2.h`.

Alice needs a complete **Microsoft Edge WebView2 Runtime**. The app finds it in
the per-user or per-machine Edge WebView folder and says how to install it if
missing. The runtime is not bundled; Alice's 195 KB loader is.

Windows downloads are published on the [latest release](https://github.com/fuvji/alice/releases/latest):
**Alice-Setup.exe** (per-user installer with a Desktop shortcut, Start Menu
shortcut, uninstaller and App Paths entry), **Alice-Portable.exe**,
**Alice-Portable.zip** (app, CLI, icon, licence and README), **alice-cli.exe**
and **SHA256SUMS.txt**. Alice also builds from source in about a minute.
`scripts/install.ps1` adds the per-user Start Menu shortcut, Desktop shortcut
and App Paths entry, so **Alice** appears in Start and Windows search and works
from Win+R without administrator rights (`-NoDesktop` skips the Desktop
shortcut). `scripts/package.ps1` stages the downloads under `dist/` and needs
Inno Setup 6 for the setup program; the tag-triggered `release` workflow runs
the tests, builds, packages, smoke-tests the installer and publishes the
release. The downloads are not code-signed yet, so Windows SmartScreen can warn
on first launch.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test        # 88 tests
./scripts/build.sh release     # CLI + native app
./target/release/alice --self-check
./scripts/package.ps1          # dist/ downloads (Inno Setup 6 for setup .exe)
./scripts/install.ps1          # Start Menu + Desktop shortcut + search, per user
./scripts/test-find.ps1        # repeatable find-in-page runtime check
./scripts/test-traffic.ps1     # WebView2 traffic proof against a local page
./scripts/test-headers.ps1     # live header-shaping proof against a raw socket
./scripts/test-idle.ps1        # tab suspend/resume + script pause proof
./scripts/test-cosmetic.ps1    # live cosmetic-rule hiding proof
./scripts/update.ps1           # pull, rebuild and reinstall
```

Run the app with the shortcut in this folder. With no destination it opens the
local **New Tab** page; the optional argument opens a URL or search directly.

- **Alice Browser.lnk** — the normal Windows shortcut; it runs the console-free
  `Alice Browser.vbs` launcher and uses the Alice logo as its icon.
- **Alice Browser.vbs** — the same launcher; double-clicking it starts the GUI
  without a terminal window, or pass a destination:
  `wscript "Alice Browser.vbs" https://example.com`.
- **`%LOCALAPPDATA%\Alice\App\Alice.exe`** — the per-user install created by
  `scripts/install.ps1`; its Start Menu shortcut is what Windows search sees.
- **Alice Browser.cmd** — a developer fallback that builds in a console window;
  the shortcut does not use it.

The launcher builds `alice-app.exe` if it is missing, then starts the native window.
The WebView2 profile lives at `%LOCALAPPDATA%\Alice\WebView2` and is erased
before each launch while **Erase session data** is on (the default), so cookies,
cache and storage do not survive a restart. Bookmarks, history and settings are
neighbor files in `%LOCALAPPDATA%\Alice` (`bookmarks.tsv`, `history.tsv`,
`settings.conf`). The `alice` executable is still the audit/self-check CLI and
does not open a window.

The earlier app-mode fallback and its seven-day profile pruning remain in the
CLI for reference, but the native app does not launch Helium, Edge or Chrome.

Inspect a single request without opening anything:

```bash
./target/release/alice --audit "http://shop.example/checkout?utm_source=mail&fbclid=x&id=7"
```

```
input        http://shop.example/checkout?utm_source=mail&fbclid=x&id=7
resolved     http://shop.example/checkout?utm_source=mail&fbclid=x&id=7
kind         navigation

document                        ALLOW            https://shop.example/checkout?id=7
                                 upgraded to https
                                 removed 2 tracking parameters
securepubads.g.doubleclick.net  BLOCK (ad)       https://securepubads.g.doubleclick.net/tag/js/gpt.js
www.google-analytics.com        BLOCK (tracker)  https://www.google-analytics.com/collect?v=1
cdn.example.net                 ALLOW            https://cdn.example.net/app.js

filter set   3657 hosts · 12 cosmetic · 1860 site rules
session      4 requests · 2 blocked · 2 trackers removed · 1 upgraded
```

## Measured performance

`cargo run --release -p alice-core --bin alice-bench`
Windows · x86_64 · Rust 1.100.1 · release profile · one operation per iteration,
black-boxed, after warm-up.

| Operation | Path | Time | Throughput |
| --- | --- | ---: | ---: |
| Session setup | shared filter set, no parse, no copy | **13.1 ns** | 76.3 M/s |
| Filter decision, blocked host | one gate probe, shallow rule | **26.5 ns** | 37.8 M/s |
| Filter decision, clean host | one gate probe, no allocation | **19.8 ns** | 50.5 M/s |
| Filter decision, deep listed host | suffix walk under a populated subtree | **27.1 ns** | 36.9 M/s |
| URL parse | path and query in one owned target buffer | **194 ns** | 5.2 M/s |
| Intercept, rewritten navigation | owned target copy, strip in place, upgrade, decide | **193 ns** | 5.2 M/s |
| Intercept, clean subresource | borrowed URL, no copy | **51.6 ns** | 19.4 M/s |
| Cache hit, 2 KiB entry | recycled arena key, no allocation | **40.7 ns** | 24.6 M/s |
| Omnibox search resolve | engine selection and query encode, no regex | **171 ns** | 5.8 M/s |
| Bang resolve (`!gh alice`) | local map lookup | **102 ns** | 9.8 M/s |
| Cosmetic stylesheet, site page | generic plus site rules, one pass | **173 ns** | 5.77 M/s |
| Bundled filter parse | 3,657 hosts + 1,872 selectors, once per process | **2.50 ms** | — |

Each row runs 200,000–2,000,000 iterations after a 10% warm-up; three runs at
high process priority, median published (`scripts/bench.ps1`). The engine-only
release binary and the native app embed the filter set, the WebView2 loader and
the multi-size transparent Alice icon; publish the host with any number you
quote. The exact sizes are printed by `ls -l target/release/alice*.exe` and
change with the filter data.

## The request funnel

In the engine, every request goes through the same five steps, in this order:

1. **HTTPS upgrade** — before any other component sees the URL.
2. **Tracking removal** — `utm_*`, `fbclid`, `gclid`, `msclkid`, `mc_eid`,
   `_hsenc`, `igshid` and 49 more, stripped in a single pass.
3. **Filter decision** — 3,657 host rules: 273 hand-curated ad and telemetry
   rules plus 3,384 compiled from uBlock Origin's filters, privacy, badware and
   resource-abuse lists. A host line is kept only when its options leave the
   host scope intact (`$all`, `$doc`, `$important`, `$third-party`, `$3p`);
   rules scoped by resource type, domain, path, redirect, CSP or removeparam —
   and `@@` exceptions — are skipped rather than widened into global blocks.
   The same generator compiles 12 generic and 1,860 site-scoped cosmetic
   selectors from uBO and the annoyances lists, which hide cookie notices and
   overlays per site. A two-label gate answers or rejects the request in one
   probe; only hosts under a subtree with deeper rules walk the suffix chain.
   No regex, no allocation. `@@||` exceptions win when a custom list has them.
   Documents pass ad rules so a deliberate navigation still lands; telemetry is
   refused at every resource type. Procedural selectors are skipped: only plain
   CSS is injected.
4. **Header shaping** — `DNT: 1`, `Sec-GPC: 1`, referrer withheld cross-site,
   every `Sec-CH-*` client hint removed. Both header lists are static, so a
   plan is two pointer writes.
5. **Storage partition** — double-keyed to the top-level site.

The native app applies steps 1–4 to every WebView2 document and subresource.
A `WebResourceRequested` filter covers the whole page load; document requests
are distinguished by the tab's pending-document URI, and top-level links are
cancelled and re-navigated when the engine upgrades HTTPS or removes tracking
parameters. On the wire, `DNT` and `Sec-GPC` are added, client hints are
removed, and a cross-site `Referer` is set to an empty value (Chromium ignores
`RemoveHeader` for it and then omits the header). Step 5 remains an engine API
used by the CLI and audit; WebView2 owns its own cookie jar inside the profile,
which is erased before the next launch. `scripts/test-headers.ps1` proves the
wire behaviour against a raw socket. The decision borrows the request URL
unless a rule actually rewrote it, so a clean subresource allocates nothing.

## Privacy

| Behaviour | Alice |
| --- | --- |
| Telemetry or usage pings | never sent |
| Crash reports | never sent |
| Account, sign-in, sync | does not exist |
| Remote search suggestions | not implemented |
| Third-party cookies | WebView2/Chromium default within a session; profile erased before the next launch |
| Client hints | stripped from every document and subresource before it leaves the app |
| Referrer to another site | withheld on every cross-site request; same-site referrers are kept |
| Background engine services | disabled by launch switches: component updates, crash upload, pings, field trials, sync, domain reliability, client-side phishing lookups; OS single sign-on refused |
| Ad/tracker/telemetry subresources | blocked before WebView2 fetches them |
| Local history and bookmarks | stored only in `%LOCALAPPDATA%\Alice`; never uploaded |
| Filter-list updates | manual, opt-in, identifier-free |
| Location, camera, microphone, notifications, clipboard, sensors | denied at the WebView2 permission boundary |
| Local profile | `%LOCALAPPDATA%\Alice\WebView2`; erased before each launch by default |

Full detail: [`docs/PRIVACY.md`](docs/PRIVACY.md).

## Design language

Deep-space ink with iris and mint light behind smoked glass. Type is thin —
200 and 300, never bold. Every corner is a curve; no squares, no plate behind
the mark, and every icon is a stroke or a vector rather than a letter. The
interface is one inline document with no web fonts, no icon library and no
third-party request.

The website in [`site/`](site/) is that language applied: one dark file, inline
CSS and JS, strict CSP, zero external origins, and a download chooser that reads
the visitor's OS and architecture locally to recommend the matching target.

## Project layout

```
crates/alice-core/       engine, zero dependencies
  src/url.rs             strict URL parser
  src/omnibox.rs         local URL-vs-search resolution
  src/filter.rs          host-rule engine + fast hasher
  src/privacy.rs         de-tracking, headers, partitions
  src/cache.rs           byte-bounded LRU with secure wipe
  src/session.rs         the request funnel
  assets/blocklist.txt   3,657 hosts · 12 generic + 1,860 site cosmetic rules
  src/bin/alice-bench.rs measurement binary
crates/alice-app/        native Win32 window + raw WebView2 COM
  src/main.rs           native window entry point (Windows; engine/CLI portable)
  src/app.rs            window, tabs, menu, bookmarks, history, traffic policy
  src/app/bookmark_ui.rs bookmark chips, right-click menu, dark edit dialog
  src/app/check.rs      isolated runtime check modes and their injected scripts
  src/app/pages.rs      embedded HTML/CSS/JS templates: New Tab, internal and blocked pages, find bar
  src/icons.rs          anti-aliased thin-line toolbar icons (GDI+)
  src/webview2.rs       environment, per-tab controllers, events
  src/win32.rs          minimal user32/gdi32/ole32 bindings
crates/alice-shell/      CLI, audit, legacy app-mode launcher
tests/traffic/           fixture for the WebView2 traffic proof
tests/find/              fixture for the repeatable find-in-page check
runtime/                 embedded WebView2Loader.dll, Alice icon + provenance
installer/               Inno Setup per-user installer script
site/                    single-file website with Windows download links
.github/workflows/       CI, filter refresh and tagged release packaging
deploy/worker.js         asset worker with strict CSP
docs/                    architecture, privacy, building
scripts/                 build and filter-update wrappers
  lib/http-server.ps1   shared raw-socket HTTP fixture helper for proof scripts
```

## Tests

```
cargo test --workspace --release
```

88 automated tests: 65 unit tests in `alice-core` (URL edge cases, omnibox
engines and bangs, tracker stripping, header policy and the referrer switch,
partition keys, filter exceptions, gate/category agreement under duplicate
rules, site-scoped cosmetic rules and selector safety, LRU eviction, cache
wipe, arena slot recycling, shared URL components, one owned target buffer for
path and query, in-place query filtering, a fresh profile directory per launch,
lock-safe profile pruning and command-line profile matching), 10 integration tests in
`tests/engine.rs` (deterministic fuzzers for the URL and filter parsers,
bundled-data assertions, engine and bang behaviour), 9 native app tests (two
idle-rest policy tests, bookmark address normalisation, bookmark dialog
clamping, New Tab engine form, blocked subresources, rewritten and clean
clicked links, shaped subresource headers), 3 shell tests and 1 documentation
test.

`alice --self-check` runs 14 more checks inside the shipped binary against the
shipped filter set, so a broken list or regressed funnel fails before a window
opens.

`scripts/test-find.ps1` launches the release app with `--find-check` against
`tests/find/index.html`. The app injects the real closed-shadow bar, drives its
real Ctrl+F and Escape listeners, types a query, steps next twice and previous
once, and writes the observed count and active index to an isolated profile.
The script asserts all twelve facts and exits non-zero on a regression.

`scripts/test-traffic.ps1` starts the release app against a local page and
asserts four runtime facts in its opt-in trace log: an ad subresource, a tracker
subresource and a telemetry subresource are refused, and a clicked `http://`
link carrying `utm_source` and `fbclid` is rewritten to its clean `https://`
form. It runs in an isolated `ALICE_DATA_DIR` and enables `ALICE_TRACE=1`, so it
does not create a log during normal use or touch the real profile.

`scripts/test-headers.ps1` starts a raw local HTTP listener and opens a page
that embeds one same-site (127.0.0.1) and one cross-site (127.0.0.2) image, then
clicks a link to another host. It inspects the headers WebView2 actually put on
the wire and asserts thirteen facts: `DNT: 1` and `Sec-GPC: 1` on the document,
both images and the clicked navigation; no `Sec-CH-*` or `x-client-data` on any
request; no `Referer` on the cross-site image or the clicked cross-site
navigation; and the `Referer` kept on the same-site image. It also runs in an
isolated `ALICE_DATA_DIR` with `ALICE_TRACE=1`.

`scripts/test-idle.ps1` launches the app with `--idle-check` and two local
URLs. The app opens the second tab, lets the real idle governor suspend the
hidden first tab, holds it suspended for two seconds, then activates it again.
A counter in the first page requests `/tick?n=N` every 100 ms. The script
asserts thirteen facts: the app confirmed the suspend and the resume, the URL
and title survived, the page loaded once, the hidden tab still ticked before
suspension, ticks stopped for the whole suspended window, the counter
continued past its previous value afterwards, never reset, and ticks resumed,
and the trace log records both `sleeping` and `resumed`.

`scripts/test-cosmetic.ps1` launches the app with `--cosmetic-check` against
`http://24ur.com:PORT/`. That mode adds a check-only host-resolver rule that
maps `24ur.com` to loopback, so the bundled site rule for that host applies to
a local fixture page. The script asserts eight facts: the mapped host reached
the local server, the fixture was served, a generic selector hid its element,
the `24ur.com` site rule hid its element, another site's selector did not
apply, a control element stayed visible, no runtime error occurred, and the
trace log shows the mapped host.

## Roadmap and Helium comparison

[Helium](https://helium.computer/) is the reference point: a Chromium browser
with built-in blocking, fingerprint resistance, vertical tabs, split view, tab
groups, hibernation, extensions and bangs. Alice now has the core mechanics:
real tabs, page-focused shortcuts, a local start page, a native frame,
bookmarks, history, protection settings, zoom, a native menu, uBlock Origin
host lists compiled into the engine, site-scoped cookie-banner hiding, a local
bang and multi-engine search resolver, sleeping tabs with a low memory target,
automatic idle governance, and header shaping on live WebView2 traffic. It is
not at parity yet. What is still missing:

- Full uBlock Origin parity: network rules with options, scriptlet/procedural
  cosmetic filters (skipped today), per-site switch-off and filter-list update
  inside the app. WebView2 cannot load Chromium extensions, so Alice compiles
  the lists into `alice-core` instead.
- Bookmark overflow on the bar: every bookmark is listed with Edit and Delete
  on `alice:bookmarks`, but the bar has no overflow dropdown for chips past the
  right edge.
- Third-party cookie blocking and a per-site cookie policy beyond the erased
  profile.
- Fingerprint resistance beyond client hints and referrer policy (canvas,
  WebGL, fonts, timezone, user agent). Consistent spoofing is hard; Alice does
  not fake it yet.
- Vertical tabs, split view and tab groups.
- Downloads UI, private windows, session restore and a full settings surface
  beyond the protection, search and interface sections.
- Customizable shortcuts, web apps and session reports per site.
- Code signing for the Windows installer, a background update service and
  default-browser registration. `scripts/update.ps1` is the current repeatable
  source update from a checkout.
- Cosmetic filter updates that do not restart the shell.

Done since the first comparison: local bangs, selectable search engines with
direct Settings chips, right-click bookmark editing and deletion, an
address-bar edit menu with select-all/copy/paste, a dark-only interface with
dark native menus, a cleaner New Tab without quick links, sleeping tabs with
low memory targets, a full-rest idle governor (30 s foreground / 3 s
background, every tab suspended when idle or in the background), header shaping
on subresources and documents, environment hardening switches, a cookie-notice
toggle, settings hardening, site-scoped cosmetic rules, deterministic parser
fuzzers, runtime proofs for headers, traffic, find-in-page, tab suspend/resume
and cosmetic-rule hiding, and a release pipeline with a Windows setup program,
portable builds and checksums.

## Honest limits

- Alice is a native shell over the platform WebView2 engine, not a new
  rendering engine. It is not at Helium parity yet: Helium's Chromium-level
uBlock Origin with scriptlets and CNAME uncloaking, fingerprint noise,
vertical tabs, split view, tab groups, containers, private sync, onboarding and
auto-update are not present in Alice.
- The native window has horizontal tabs only; there is no vertical strip,
  split view or tab groups. Inactive tabs are kept on WebView2's low memory
  target and suspended after the idle grace period; a suspended tab resumes in
  place when activated.
- The engine's ad/tracker/telemetry decision and header shaping are applied to
  every WebView2 document and subresource in the app. The storage partition is
  an engine API only; WebView2 owns its cookie jar inside the profile, which is
  erased before the next launch by default.
- Cosmetic filtering injects plain CSS only. Procedural selectors and scriptlets
  are skipped, and CSS is injected after a document commits, so a banner can be
  visible for a frame on slow pages.
- There is no password manager, sync, private-window mode or download manager,
  and no Chromium extension support.
- Alice does not perform TLS interception and never will.
- Alice removes profiling surfaces; it does not route traffic through an
  anonymity network and does not claim to defeat a global adversary.
- The bundled filter set is uBlock Origin's host rules compiled into the
  engine; it is not the full uBO extension, and WebView2 cannot load extensions.
- The native window is Windows-only in this build. `alice-core` and the `alice`
  audit/CLI build and run on macOS, Linux and SteamOS; their native window hosts
  are the next port. The website detects the visitor's OS and architecture and
  offers prebuilt downloads on Windows x64, with source build steps elsewhere.
- The Windows setup and portable downloads are not code-signed yet; SmartScreen
  can warn on first launch.

## Licence

Proprietary, all rights reserved. Documentation in this repository is readable
for evaluation. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Website: the origin in `origin.txt` (one edit switches the app home, launcher and site display).
