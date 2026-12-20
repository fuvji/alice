# Architecture

Alice is split into a policy engine with no dependencies and a native shell
that owns the window. Everything that decides what a request may do lives in
`alice-core`; the Win32 frame, tab strip, toolbar and one embedded WebView2
controller per tab live in `alice-app`; `alice-shell` is the audit and
self-check CLI.

```
            address bar
                 │
           omnibox::resolve        URL or search, decided locally
                 │
        ┌────────▼────────┐
        │     Session     │        one per window, no account
        └────────┬────────┘
                 │
   1. HTTPS upgrade (before any observer sees the URL)
   2. Tracking parameter removal
   3. FilterEngine::decide  ── ads / trackers / telemetry
   4. HeaderPlan            ── DNT, Sec-GPC, no referrer, no client hints
   5. Storage partition     ── double-keyed to the top-level site
                 │
          allow │ block
                 ▼
             webview
```

## Crates

| Crate | Deps | Responsibility |
| --- | --- | --- |
| `alice-core` | none | URL parsing, omnibox, filtering, de-tracking, headers, LRU cache, session funnel |
| `alice-app` | `alice-core` | Native Win32 window, tab strip, toolbar, address bar, raw WebView2 COM host |
| `alice-shell` | none by default | Audit/self-check CLI and legacy app-mode launcher |

`alice-core` has an intentionally empty dependency tree. It builds in under a
second, can be fuzzed without a browser, and cannot be broken by a transitive
dependency update.

## Why the engine is separate

A browser's privacy promises are only as good as the code path that enforces
them. Keeping that path free of third-party crates means the entire policy
surface is reviewable in one sitting: `filter.rs`, `privacy.rs`, `session.rs`.
The unusual parts are the ones worth reading, and there are few enough of them.

## Tabs and focus

`App` owns a `Vec<Tab>`. A tab has a stable id, its own
`ICoreWebView2Controller`, its core view, a title and its current URL. The
active tab is an index; every other controller is set invisible. Creating a
tab is asynchronous: WebView2 calls back with a controller, and the callback is
tagged with the tab id so a late or failed creation cannot attach to the wrong
tab. Closing removes the tab from the vector first, then closes the controller
and releases its interfaces; the neighbouring tab is activated, and closing
the last tab closes the window.

The tab strip and toolbar are painted and hit-tested by Win32, not by a web
page. Each tab has a close hit box and the strip has a **+** control;
middle-click on a tab closes it. Tab width shrinks from 210 px toward 64 px as
tabs are added, then the title is ellipsised. Back, forward, reload, bookmark and
menu are thin-line icons drawn with GDI+ (loaded at runtime from the
`gdiplus.dll` that ships with Windows) on a 24-unit grid with anti-aliased
strokes, round caps and round joins. They never depend on an icon font, so they
cannot fall back to tofu boxes on a machine with a different symbol font, and
they scale with each button at every DPI. Toolbar buttons stay plain at rest
and show a soft circular fill on hover or press. The window uses DWM rounded
corners and a caption color that matches the dark chrome where Windows 11
supports it. Chrome type is Segoe UI Light (`FW_LIGHT`); internal pages and
the find bar use weight 300 (200 for display numbers) with `font-synthesis`
disabled, so no view ever renders bold. An always-on bookmarks bar sits under
the toolbar and is one more painted hit region, not another child window. The
address pill draws an accent ring while the edit has keyboard focus, keeps
typed text when a page changes source meanwhile, and moves focus back to the
page after a search or address jump.

The window code is split by concern: `crates/alice-app/src/app.rs` owns the
frame, tabs and events; `app/bookmark_ui.rs` owns bookmark hit-testing, the
bookmark right-click menu, clipboard copy, address normalisation and the dark
modal bookmark editor; `app/check.rs` holds the isolated runtime check modes
(`--find-check`, `--cosmetic-check`, `--idle-check`); `app/pages.rs` holds the
embedded HTML/CSS/JS templates for the find bar, New Tab, the internal
`alice:` pages and the blocked page; `icons.rs` draws the toolbar glyphs. The
check modes share the normal window and event path and add only their scripts,
timers and result files.

## Chrome, bookmarks and edit menus

The interface is dark only: the window, tabs, toolbar, bookmarks bar, menus,
dialogs and internal pages use the same ink palette, and the process requests
dark native Win32 menus through `uxtheme` ordinals 135/136. Right-clicking a
bookmark chip opens a menu with Open bookmark, Copy link, Edit bookmark… and
Delete bookmark. Copy link writes the address to the Windows clipboard only on
that explicit command. Edit bookmark opens a modal owner-drawn dialog with
title and address edit controls; the address is normalised through
`resolve_with` as `https://` unless it is a valid `http://` or `https://` URL,
and Save writes `bookmarks.tsv` immediately. Delete removes the bookmark and
saves at once. The dialog opens near the clicked chip (or centred) and is
clamped inside the monitor work area, so it stays fully on screen when the
window is maximized or near a screen edge. `&` in bookmark and tab labels is
drawn literally. The bookmarks page lists every bookmark — including chips that
overflow the bar — with Edit and Delete buttons. Edit posts a window message so
the modal editor runs outside the WebView2 callback; Delete removes the entry
and re-renders the page in place.

Right-clicking the address bar opens a native edit menu with Undo, Cut, Copy,
Paste, Delete and Select all. Before a command runs the bar takes focus, clears
its `Search or enter address` hint and selects its text, so Paste on an
unfocused bar replaces the address instead of inserting ahead of the hint.
`Ctrl+A` is handled explicitly in the edit subclass, `Ctrl+L` and `Ctrl+K`
focus the bar and select its text, and Esc restores the active tab's address.
The main ⋮ menu has cleaner labels and shortcuts; Clear history lives on the
Settings page (`alice:settings`) rather than in the main menu. Settings lists the five search engines as direct chips
and adds a separate **Hide cookie notices & overlays** switch (`cosmetic_css`)
next to the other protection switches.

There are two keyboard paths. Window and address-bar keys go through `WM_KEYDOWN`
and the edit subclass. Page-focused keys go through
`ICoreWebView2Controller::add_AcceleratorKeyPressed`; only key-down and
system-key-down events are handled, which avoids running a reload twice on the
key-up. Mutations that can re-enter COM — new, close and cycle — are posted to
the main message queue instead of running inside the WebView2 callback. Closed
tab URLs are pushed onto a small stack so `Ctrl+Shift+T` can reopen the last
one; `Ctrl+Shift+T` is posted through the message queue when the page has
focus, like the other tab mutations.

## Idle governor

The window owns a 2 s timer (`SetTimer`, `IDLE_TICK_MS`) and also runs the
governor on `WM_ACTIVATE`, on minimize and on native input. Each tick reads
`GetForegroundWindow`, `IsIconic` and `GetLastInputInfo`. Alice counts as
background when it is minimized, not the foreground window, or the user has
been idle for 30 s (`USER_IDLE_MS`).

- Every hidden tab is kept on `ICoreWebView2_19::put_MemoryUsageTargetLevel`
  low (1) and its active state is cleared. The active tab gets the normal
  target only while Alice is foreground and the user is present.
- A hidden tab that has been inactive past the grace period is suspended with
  `ICoreWebView2_3::TrySuspend`. The grace is 30 s in a foreground window and
  3 s when Alice is background or the user is idle. The call is asynchronous:
  its completion handler confirms success before the tab counts as sleeping,
  and a failure (for example because the page is playing audio) leaves the tab
  awake and is retried on the next tick. A tab that becomes visible while the
  request is pending is resumed at once.
- After a 3 s grace once Alice is minimized, in the background, or idle for
  30 s (about 33–35 s from the last input on the 2 s tick), Alice enters **full
  rest**: every controller, including the active one, is hidden, set to the low
  memory target and suspended with `TrySuspend`, so scripts stop and renderer
  resources are released. Native input messages (`WM_MOUSEMOVE`, keys, clicks,
  wheel) and window activation resume the active tab in place; a background
  rest wakes immediately on `WM_ACTIVATE`. Hidden tabs stay suspended until
  activated. No timer polls while resting; only the 2 s idle tick runs.
- Activating a tab calls `Resume` first if it was suspended, then makes it
  visible, sets the normal memory target and refreshes its activity timestamp.
  Page state, history and URL survive suspension.
- The policy (`is_background`, `sleep_threshold_ms`) is pure and unit-tested;
  the trace log records `session resting`, `session awake` and `tab N sleeping`
  / `tab N resumed` when enabled.
- `scripts/test-idle.ps1` proves the whole path on a live WebView2 view: the
  hidden tab's timer still ticks after another tab takes focus, stops for the
  two-second suspended window, and continues from the next counter value after
  the tab is activated, with a single document request and no loss of URL or
  title.

A new tab loads a local, inline **New Tab** page with a search box for the
selected engine through `NavigateToString`; no request is made to render the
start surface. The search box posts the engine's own action and query key
(`q` for DuckDuckGo, Brave, Google and Bing, `query` for Startpage), and typed
address-bar text goes through `resolve_with(&input, engine(&app.engine_key))`
so `!bangs` and engine choice behave the same in both places. The address
bar shows a placeholder until focused, then restores the active tab's URL or
the placeholder on tab switches. `alice:bookmarks`, `alice:history` and
`alice:settings` typed into the address bar open the same internal pages as the
menu and shortcuts.

Find-in-page is a self-contained script injected with
`ICoreWebView2::ExecuteScript`. It builds a closed-shadow-DOM rounded bar,
highlights text without touching page styles, reports the match count, and
steps matches with Enter/Shift+Enter. `Ctrl+F` and the ⋮ menu call the same
path; Esc removes highlights and the bar. `--find-check` injects the same
script into `tests/find/index.html`, drives its real keyboard listeners, and
reports the observed state through the document title; a native handler writes
that JSON and closes the isolated run. `scripts/test-find.ps1` asserts it.

The window owns one `Session`, shared by every tab. Bookmarks (☆/Ctrl+D),
history (`Ctrl+H`), the native ⋮ menu, protection toggles, the always-on
bookmarks bar and zoom are app state; bookmarks, history and settings are written to
`%LOCALAPPDATA%\Alice` and reloaded on the next launch. Internal
`alice:bookmarks`, `alice:history` and `alice:settings` pages use the same
controller and are rendered with `NavigateToString`. Settings switches are
`alice:settings?toggle=…` links; navigation is cancelled and the page is
re-rendered in place, so the settings tab never becomes a failed internal load.

A named per-user mutex makes the app single-instance. A second launch finds the
existing `AliceNativeWindow`, restores and focuses it, and exits before creating
a WebView2 environment.

## The filter engine

Rules are host-anchored, derived from EasyList syntax. The generated block
comes from uBlock Origin's `filters`, `privacy`, `badware` and `resource-abuse`
lists through `scripts/update-filters.sh`, with redundant subdomains of a
hand-written rule removed so the first category stays stable:

```
||doubleclick.net^        block the host and every subdomain
@@||good.tracker.test^    exception, always wins
##.ad-slot                cosmetic rule, compiled into a stylesheet
! [trackers]              section tag, carried as the block reason
```

The shipped set is 3,657 host rules (273 hand-written, 3,384 generated), 12
generic selectors and 1,860 site-scoped cosmetic rules. The generator keeps a
network rule only when its options leave the host scope intact (`$all`, `$doc`,
`$important`, `$third-party`, `$3p`). Rules scoped by resource type, domain,
path, redirect, CSP or removeparam, and `@@` exceptions, are skipped instead of
being widened into global host blocks.

Matching walks the host's suffixes. `a.b.example.com` probes three keys in one
flat map. There is no regex engine, no trie allocation per request, and no
per-request string building. Path-scoped and wildcard rules are counted and
skipped rather than widened: turning `example.com/banner/*` into a block on all
of `example.com` would break sites, which is worse than missing an ad.

Document requests are allowed through ad and tracker rules so a deliberate
navigation still lands. Telemetry hosts are refused at every resource type.

The parser also compiles **site-scoped cosmetic rules** (`domain##selector`)
from uBlock Origin's cookie and annoyance lists into a second map keyed by
domain, capped at 24,000 rules and 512 selectors per host. At document
commit the app asks the engine for the stylesheet for that host: the generic
selectors plus every rule whose domain is a suffix of the host (so
`example.com` rules also apply on `www.example.com`). Only plain CSS selectors
are accepted; procedural selectors and anything containing braces or
at-rules are skipped at parse time, and the injected stylesheet is bounded by
a 128 KiB CSS budget.

Exact host rules match without allocation. For clean hosts, a small gate map
of second-level labels rejects the request in one probe when no listed subtree
can match; only hosts under a populated subtree walk the full suffix chain.
The bundled list is parsed once per process into an `Arc` shared by every
`FilterEngine` clone and every `Session::new`, so opening a session or
flipping a setting costs no parsing.

## Request interception in the native app

Each controller installs a `WebResourceRequested` filter for `*` before its
first navigation, so the start page and every later page pass through
`alice-core`. The callback checks whether the request URI matches the tab's
pending document; non-document requests go to `Session::intercept` as
`ResourceType::Other` and are answered with a synthetic 403 when refused. This
is what makes a blocked image or script fail before WebView2 can fetch it.

Top-level navigation takes a separate path because WebView2 cannot rewrite a
request in place. `NavigationStarting` runs the same engine funnel; if the
engine upgrades the scheme or removes tracking parameters, the app cancels the
navigation and starts a new one at the rewritten URL. A blocked document is
replaced with a local Alice policy page. A controller-owned session setting
changes immediately when a menu toggle flips; the next request sees the new
policy.

Allowed requests are also **shaped** before WebView2 sends them. The document
path uses `header_plan(is_third_party(host, top))`; subresources use the plan
from `Session::intercept`. `web_resource_shape` walks the request headers:
`DNT: 1` and `Sec-GPC: 1` are set with `SetHeader`, every `Sec-CH-*` hint and
`x-client-data` is removed, and a cross-site `Referer` is set to an empty
value. `RemoveHeader` is a no-op for `Referer` because Chromium recomputes it
after the event, while an empty value wins and the header is omitted on the
wire. `scripts/test-headers.ps1` proves this against a raw socket.

After a document commits, the app executes the engine's cosmetic stylesheet
for the page host in an injected style element. The CSS hides elements with
`display:none!important`; nothing is loaded from the network for it.
`--cosmetic-check` adds a check-only host-resolver rule that maps `24ur.com`
to loopback, so the bundled site rule for that host applies to a local
fixture page; the page reports computed `display` values through the
document title. `scripts/test-cosmetic.ps1` asserts that a generic selector
and the `24ur.com` selector hide their elements, a selector from another
site's rule does not apply, and a control stays visible.

## Engine hardening

The environment is created with Alice's own `ICoreWebView2EnvironmentOptions`
COM object, which passes `ENGINE_ARGUMENTS`: background networking and
background mode off, component updates and background component extensions
off, crash upload, pings, field trials, sync, domain reliability and
client-side phishing detection off, Privacy Sandbox APIs, ad topics, attribution
reporting, interest groups, private aggregation, shared storage, trust tokens,
related-website sets, segmentation and network time queries off, Edge's
identity/shopping/on-ramp features off, forced dark mode on, `--lang=en-US`
and `--accept-lang=en-US,en`. It reports the target compatible browser version
as the version of the runtime found on disk and refuses OS single sign-on. Its
`QueryInterface` answers only `IUnknown` and `ICoreWebView2EnvironmentOptions`,
so the loader's probes for newer options interfaces fail cleanly instead of
reading past the vtable. `ICoreWebView2Settings` turns off web messages, script
dialogs and host objects; `ICoreWebView2Settings4` turns off password autofill;
`ICoreWebView2Settings8` turns off SmartScreen reputation checks. Every
permission request is answered with `DENY`.

## Logging

Normal launches do not create or append an app log; startup removes a previous
`app.log`. Diagnostics are opt-in with `ALICE_TRACE=1`, which the automated
traffic proof enables in an isolated data directory. The native executable is a
GUI subsystem binary, and the normal shortcut starts it through `wscript`-hosted
`Alice Browser.vbs`, so neither shows a console window.

## Zero footprint

- No telemetry code path exists in the binary, not even a disabled one.
- No account system, no sync, no server component.
- Session storage is double-keyed by the engine.
- The native app keeps a local WebView2 profile at
  `%LOCALAPPDATA%\Alice\WebView2`. With **Erase session data** on (the default)
  it is deleted before each launch; nothing in it is uploaded by Alice.
- Bookmarks and history are plain local files (`bookmarks.tsv`, `history.tsv`),
  written only on this machine; history can be cleared from the menu.
- The cache overwrites bytes before dropping them.
- The shell ships no analytics, no crash reporter and no update pinger.

Filter-list updates are opt-in and fetch a static list; the request contains no
identifier.

## Size

Release builds use fat LTO, a single codegen unit, `panic = "abort"` and
stripped symbols. The engine has no dependencies, so the link line is short by
construction. Anything that would grow the binary has to justify itself against
a measured cost.

## Packaging and releases

`scripts/package.ps1` stages `dist/`: `Alice-Portable.exe` (the native app),
`Alice-Portable.zip` (app renamed `Alice.exe` plus CLI, icon, licence and
README), `alice-cli.exe`, `SHA256SUMS.txt`, and — when Inno Setup 6 (`ISCC.exe`)
is present — `Alice-Setup.exe` from `installer/alice.iss`. The installer is
per-user (`PrivilegesRequired=lowest`), defaults to
`%LOCALAPPDATA%\Alice\App`, creates Start Menu and Desktop shortcuts, registers
`Alice.exe` under HKCU App Paths and ships an uninstaller.

`.github/workflows/release.yml` runs on `v*` tags (and manually without
publishing): it tests the workspace in release mode, builds, runs the CLI
self-check, installs Inno Setup, packages (passing the `alice-core` version to
the installer and writing LF-only checksums), verifies every download,
smoke-tests silent install and uninstall on a runner, uploads artifacts and
creates or refreshes a GitHub release with the five files; re-running a tag
build clobbers the assets and updates the notes. The website's download buttons point at
`releases/latest/download/…`, and `scripts/install.ps1` installs from a local
checkout with the same shortcuts and App Paths registration.

## Honest limits

Alice is a native shell over the platform WebView2 engine, not a new rendering
engine. That means:

- The HTML/CSS/JS engine is the installed WebView2 Runtime. It is updated by
  Microsoft, not by Alice.
- The native shell installs `WebResourceRequested` for every controller and
  applies the engine to subresources as well as top-level documents, including
  header shaping. The storage partition remains an engine API only: WebView2
  owns its cookie jar inside the profile, which is erased before the next
  launch by default.
- Tabs are horizontal only. There is no vertical tab strip, split view, tab
  grouping or containers. Inactive tabs get the low memory target and are
  suspended after 30 s (3 s in the background); after 3 s background or 30 s of
  user idle every tab enters full rest. There is no tab-tree UI or per-site
  sleep list.
- Unlike Helium, Alice has no Chromium-level uBlock Origin with scriptlets or
  CNAME uncloaking, no fingerprint noise (canvas, WebGL, fonts, timezone, user
  agent), no private sync, no onboarding flow, no auto-updater and no
  third-party cookie blocking beyond the erased profile.
- Cosmetic filtering injects CSS only: procedural selectors and scriptlets are
  skipped, and CSS is injected after the document commits, so a banner can be
  visible for a frame on slow pages.
- There is no password manager, sync, private mode or download manager, and
  WebView2 cannot load arbitrary Chromium extensions.
- Settings exposes five search-engine chips, zoom, six protection switches
  (ad blocking, HTTPS upgrade, tracking removal, referrer policy, cosmetic
  cookie-notice hiding, session erase) and history/cache clearing; there is no
  per-site allow list or full settings surface for every WebView2 policy.
- The Windows setup and portable downloads are not code-signed yet, and there
  is no automatic update service or default-browser registration.
- Alice does not perform TLS interception and never will.
- A browser is not a sandbox boundary by itself. Alice relies on the OS
  webview's process isolation.
- Right-click bookmark actions apply to chips visible on the bar; the
  bookmarks page covers every other bookmark with Edit and Delete. There is no
  overflow dropdown on the bar itself.
- Alice does not claim to defeat a global adversary. Tor routes traffic; Alice
  removes profiling surfaces. They solve different problems.

## Benchmarks

`alice-bench` measures the engine's real hot paths on the machine that runs it:

```
cargo run --release -p alice-core --bin alice-bench
```

Results are published with the host described, because a nanosecond figure
without a machine is a slogan rather than a measurement.
