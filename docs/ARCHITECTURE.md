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
menu are vector icons drawn with GDI lines and polygons, not an icon font, so
they cannot fall back to tofu boxes on a machine with a different symbol font.
A compact bookmarks strip sits under the toolbar and is one more painted hit
region, not another child window.

There are two keyboard paths. Window and address-bar keys go through `WM_KEYDOWN`
and the edit subclass. Page-focused keys go through
`ICoreWebView2Controller::add_AcceleratorKeyPressed`; only key-down and
system-key-down events are handled, which avoids running a reload twice on the
key-up. Mutations that can re-enter COM — new, close and cycle — are posted to
the main message queue instead of running inside the WebView2 callback.

A new tab loads a local, inline **New Tab** page with a search box through
`NavigateToString`; no request is made to render the start surface. The address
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
history (`Ctrl+H`), the native ⋮ menu, protection toggles, the bookmarks strip
and zoom are app state; bookmarks, history and settings are written to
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

Matching walks the host's suffixes. `a.b.example.com` probes three keys in one
flat map. There is no regex engine, no trie allocation per request, and no
per-request string building. Path-scoped and wildcard rules are counted and
skipped rather than widened: turning `example.com/banner/*` into a block on all
of `example.com` would break sites, which is worse than missing an ad.

Document requests are allowed through ad and tracker rules so a deliberate
navigation still lands. Telemetry hosts are refused at every resource type.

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

## Honest limits

Alice is a native shell over the platform WebView2 engine, not a new rendering
engine. That means:

- The HTML/CSS/JS engine is the installed WebView2 Runtime. It is updated by
  Microsoft, not by Alice.
- The native shell installs `WebResourceRequested` for every controller and
  applies the engine to subresources as well as top-level documents. Header
  shaping and the storage partition are still not wired into WebView2.
- Tabs are horizontal only. There is no vertical tab strip, split view, tab
  grouping or hibernation; inactive controllers remain live.
- There is no password manager, sync, private mode or download manager, and
  WebView2 cannot load arbitrary Chromium extensions.
- Zoom, five protection switches, ephemeral-profile control and the bookmarks
  strip are available; there is no full settings surface for every WebView2
  policy.
- Alice does not perform TLS interception and never will.
- A browser is not a sandbox boundary by itself. Alice relies on the OS
  webview's process isolation.
- Alice does not claim to defeat a global adversary. Tor routes traffic; Alice
  removes profiling surfaces. They solve different problems.

## Benchmarks

`alice-bench` measures the engine's real hot paths on the machine that runs it:

```
cargo run --release -p alice-core --bin alice-bench
```

Results are published with the host described, because a nanosecond figure
without a machine is a slogan rather than a measurement.
