# Architecture

Alice = a dependency-free policy engine (`alice-core`) + a Windows native window (`alice-app`) + a CLI/launcher (`alice-shell`).

```
address bar → omnibox::resolve → Session
  1 upgrade HTTPS → 2 strip tracking params → 3 filter hosts
  → 4 shape headers → 5 partition storage → allow / block
```

## Crates

| Crate | Deps | Role |
| --- | --- | --- |
| `alice-core` | none | URL parse, DuckDuckGo-only omnibox, filters, de-tracking, headers, LRU cache, session funnel |
| `alice-app` | `alice-core` | Win32 frame, tabs, toolbar, bookmarks, settings, WebView2 COM host, auto-update (Windows) |
| `alice-shell` | `alice-core` | audit/self-check/stats CLI; macOS/Linux app-mode launcher with disposable profile |

`alice-core` builds in about a second, has no transitive dependencies and can be fuzzed without a browser.

## Window and chrome

`App` owns tabs, each with its own `ICoreWebView2Controller`, core view, title, URL, and audio flags (`audible`, `muted`). Closing a tab releases its interfaces and activates the neighbour; closing the last tab exits at once. `WM_CLOSE` (the X button, Alt+F4, the system menu) and the last-tab close call `fast_exit()`: it starts the pending update helper when `update_ready` is set on an installed auto-update build, then calls `ExitProcess(0)` without waiting for WebView2 teardown. A named mutex keeps one instance; a second launch restores the existing window, or forwards its URL to the running window with `WM_COPYDATA`.

The chrome and bookmarks bar are painted and hit-tested in Win32, not a web page. The layout is one Helium Compact bar (36 px): Back, Forward, Reload, the address field with the Star inside its right end, inline tabs with the new-tab button directly after the last tab, and Menu. One `chrome_layout` geometry source feeds paint, hit tests, EDIT placement and window layout. Controls are 28 px tall with 3 px gaps and 14 px pill radii; GDI+ stroked icons sit in 20 px glyph boxes on a 24-unit grid (runtime `gdiplus.dll`, no icon font). Back/Forward dim when disabled. Tabs are 14 px pill fills without an underline; the close cross appears on the active or hovered tab. The address field is a pill-shaped native EDIT with a 1 px outline that turns into a 2 px accent ring on focus. Single-line EDIT text is top-aligned, so the EDIT window is a centered 18 px text band (`EDIT_BAND`) inside the 28 px field and the parent paints the full rounded field behind it in `FIELD_BG`; the EDIT has 10 px left and right margins. At 96 DPI the placeholder text center is 47.5 px, equal to the field center. Right-click opens a native edit menu (Undo, Cut, Copy, Paste, Delete, Select all) that focuses, clears the hint and selects text first.

The **Main Menu** is a custom owned popup (`app/menu.rs`, class `AliceMenuWindow`), not a native Win32 menu. It is a 280 px wide rounded surface (12 px corners, 1 px toolbar-line outline, `CS_DROPSHADOW`) with 6 px padding, four sections separated by thin lines, and selectable 28 px rows with 8 px rounded hover surfaces in `ACTIVE_TAB`. Rows use thin weight-100 labels, 16 px GDI+ line icons (Search, History, magnifier plus/minus, bookmark, shield, lock, tag, sliders, globe, download, check), right-aligned shortcuts in a 92 px trail column, and an accent check mark for each enabled protection toggle. Two rows were added in 1.1.6: **Set as default browser** (`MENU_DEFAULT`, opens Windows Default apps) and **Install update & restart** when a verified update is ready. The popup captures the mouse and focus, supports Up/Down/Enter, Escape, right-click and Alt+F4, closes on outside click without taking focus from the clicked window, restores focus to the main window on command/Escape, and posts `WM_APP_MENU` with the row id so `handle_menu_command` runs outside the popup procedure. While `app.menu` is open, `idle_tick` counts Alice as foreground so opening the menu never starts rest. `About Alice` (menu item, `MENU_ABOUT`, `show_about`) is removed.

The bookmarks strip is 28 px and only painted when at least one bookmark exists; the WebView bounds use `books_height()`. Each chip draws the site's favicon (`16 px` ICO cached at `icons/<fnv64>.ico`; the worker tries `https://<host>/favicon.ico`, then `https://www.<host>/favicon.ico` for a bare two-label domain, validates the full ICO directory and payload bounds with `valid_ico`, checks that `LoadImageW` loads the file at 16 and 32 px and calls `DestroyIcon`, tries the next candidate on failure, removes an unusable `.part` file, and draws with `DrawIconEx`; the window thread falls back to a 32 px icon when its exact DPI size is rejected); a missing icon keeps the accent dot. Bookmark chips support right-click Open/Copy/Edit/Delete; the editor is a dark modal clamped to the monitor work area; `alice:bookmarks` lists all bookmarks with Edit/Delete. Settings (`alice:settings`) exposes protection switches, a Browser section with **Default browser** and **Updates** (`Check now`) rows, session stats and clearing actions; DuckDuckGo is the only search engine, and **Erase session data** is off by default. `fill_round` guards zero-size rects and paint skips an empty client, so a minimized window cannot panic the chrome.

Keyboard paths: window/edit keys use `WM_KEYDOWN` and the EDIT subclass; page keys use WebView2 `AcceleratorKeyPressed`. Tab mutations from callbacks post window messages to avoid COM re-entry. `Ctrl+1`…`Ctrl+8` select a tab (clamped to the last tab when fewer exist), `Ctrl+9` selects the last tab (`WM_APP_SELECT_TAB`, `selected_tab_index`), and `Ctrl+PageUp`/`Ctrl+PageDown` cycle like `Ctrl+Tab`. Middle-click on a bookmark opens it in a background tab; middle-click on a tab closes it.

## Idle governor

`IDLE_TICK_MS = 250 ms`, `REST_TICK_MS = 1,000 ms`, `SLEEP_FOREGROUND_MS = 8 s`, `SLEEP_BACKGROUND_MS = 0`, `RELEASE_AFTER_MS = 30 s`.

Each tick reads `GetForegroundWindow` and `IsIconic`. Alice counts as background when minimized or not the foreground window.

- Hidden tabs get WebView2 memory target low at once and are suspended with `TrySuspend` after 8 s foreground, or immediately in background. Completion confirms before the tab counts as sleeping; failure retries next tick.
- **Release of long-sleeping hidden tabs:** when a hidden tab has been confirmed asleep for 30 s (`should_release(now, sleep_since)` and `RELEASE_AFTER_MS`; `sleep_since` is set when `TrySuspend` completes and cleared on resume), `release_tab_view` hides and closes its controller/view and GPU textures and releases core references; its renderer process exits. The tab keeps its id, title and URL and is marked `discarded`. Selecting it calls `rebuild_tab`, which builds a fresh controller and navigates to the stored URL; `rebuilding` blocks duplicate requests, and `discarded` stays set until the controller callback succeeds, so a failed rebuild is retried by the next activation (a controller with no core view is closed and released). Back/forward history and page state reset on reactivation; boot marks are guarded by `BOOT_FLUSHED` so a rebuilt tab never appends startup marks. Release never runs while resting; `wake_rest` calls `reset_hidden_sleeps` so hidden sleeping tabs restart their 30 s awake clock when rest ends, and rest/wake proof behavior is unchanged. `scripts/profile-tabs.ps1` measures the `released` awake phase: with 15 mixed tabs commit falls from 505.3 MB (1.1.4) to 225.1 MB and renderers from 15 to 1; with 5 tabs from 296.8 MB to 183.2 MB.
- Background with zero grace → **full rest** on the first tick (≤0.25 s): every controller is hidden, set low memory and suspended. `enter_rest` slows the governor to 1 Hz; later rest ticks skip tabs that are already suspended with no COM calls, so no wake timer polls. TrySuspend requires `IsVisible=false`, so full rest is never triggered by short foreground idleness: the visible tab stays rendered while you read and never blanks.
- Once every controller confirms suspension, `trim_process_tree` calls `SetProcessWorkingSetSize(handle, -1, -1)` on Alice and its descendant WebView2 processes once per rest (`rest trim · N processes`). On the test PC this cut resting working set from 278 MB to 56 MB and private working set from 84 MB to 19 MB; commit also drops as suspended pages release memory. Wake clears the flag so a later rest trims again.
- Click, middle/right click, key, tab activation, window restore or foreground activation wake the active tab in place and restore the 250 ms timer. `WM_MOUSEMOVE` does not wake: a minimized window gets synthetic mouse messages during the minimize animation, and an unfocused resting window would only wake and immediately rest again.
- Activating a tab resumes it first if needed, then shows it and restores the normal memory target. Page state, history and URL survive.
- `ALICE_NO_REST=1` holds a foreground-like state for unattended proof scripts and the foreground phase of `scripts/measure.ps1`; `--idle-check` isolates its own stage machine.
- `scripts/test-idle.ps1` proves hidden-tab ticks stop while suspended and resume from the next value, with URL/title intact. `idle_policy_releases_long_hidden_tabs_after_they_sleep` covers the 30 s confirmed-asleep threshold and that a tab without a sleep stamp is never released; `idle_policy_resets_hidden_sleep_clock_on_wake_from_rest` checks that waking from rest restarts hidden sleeping tabs' clock; `menu_hit_testing_ignores_padding_separators_and_wide_x` and `menu_keyboard_step_skips_separators_and_wraps` cover the popup menu. `scripts/test-rest-wake.ps1` is the permanent live proof for full rest: it opens a ticking local page, minimizes until the trace shows `session resting`, `tab 1 sleeping` and `rest trim`, checks that page ticks stop, restores and focuses the window, and asserts `tab 1 resumed`, `session awake`, counter continuation with no reset, a continuous 2.5 s awake hold with Alice in the foreground, and a second rest and trim after another minimize. Its FocusKeeper helper only reacquires the foreground window when another desktop window takes it. `scripts/measure.ps1` measures real cold start, process-tree memory, commit and CPU foreground and resting. `scripts/compare-start.ps1` compares two builds in alternating back-to-back runs on the same desktop.

## Startup path

`app::run` spawns a named `alice-filter-prefetch` worker that calls `FilterEngine::bundled()` while the window is created, shown and given its WebView2 environment. `Session::new_lazy` starts without parsing the 102,725-host list and loads the shared filter engine on first use, so the window does not wait for the parse and the first request waits only if the worker has not finished. Before 1.1.4 the parse ran synchronously before `ShowWindow` and delayed both the window and the first tab by about 0.1 s. `ALICE_TRACE=1` adds `boot <stage> <ms> ms` marks (buffered, then written in one append just before the first tab logs `tab 1 ready`) that separate prefs, window creation, session, chrome, `ShowWindow`/`UpdateWindow`, environment creation, controller request, controller callback and navigation. `scripts/compare-start.ps1` reports their medians. WebView2 controller creation (about 0.27–0.41 s depending on desktop load) is the remaining critical stage and lies inside the WebView2 runtime.

## Compact chrome

`chrome_geometry(width, dpi, ids, active)` is a pure function that returns every rect in the 36 px bar: Back, Forward, Reload, address field, Star inside the field, visible tabs, optional overflow chip, New Tab after the last tab and Menu. It is unit-tested for bounds, pairwise non-overlap, close-cross containment, active-tab visibility and hidden-tab counts across widths 300–1600 at 96 DPI and 560–1600 at 120/144 DPI with 0–40 tabs. `compact_bar_embeds_star_and_places_new_tab_after_the_last_tab` checks the 300 px field cap, the Star inside the edit's right end, the `+` button directly after the last tab (or overflow chip) and the free drag space before Menu.

- The address field is capped at `FIELD_MAX = 300 px` when tabs fit; the Star sits inside the edit's right end (the child EDIT stops before it) and the first tab starts one 3 px gap after the field. The rest of the bar to the right of `+` stays empty drag space before Menu. When tabs need the width, the field shrinks to two fifths of the available span.
- A tab shows a speaker button (`tab_mute_rect`, 18 px left of the close cross) when it is audible or muted and wide enough for both glyphs; clicking it toggles `ICoreWebView2_8::put_IsMuted` for that tab.
- Tabs target 176 px and never go below 36 px. When all tabs fit at 36 px or more, all are drawn.
- When they do not fit, the bar shows a window of tabs around the active tab plus a right-aligned `+N` overflow chip; clicking the chip activates the next tab, which moves the window. The chip hides the count of tabs outside the window.
- A close cross is drawn and clickable only inside its tab. The active tab shows its cross when it is at least 64 px wide; narrower active tabs show their title and reveal the cross on hover. Inactive tabs show the cross on hover.
- `WM_GETMINMAXINFO` sets a 560×360 minimum client size so the bar cannot collapse.
- Native chrome, the Main Menu popup and edit controls use `UI_FONT_WEIGHT = FW_THIN` (100); the bookmark context menu, message boxes and title bars keep the system font. The address field and tabs use 14 px radii on 28 px controls (pills); tool hover buttons and find-bar buttons are circles; bookmark and overflow chips are pills; Main Menu rows use 8 px radii inside a 12 px rounded surface. Embedded pages and the site use weight 100 with `font-synthesis:none` and 18–20 px or pill radii. `ui_type_is_thin_and_native_controls_use_pill_radii` and `embedded_pages_use_thin_type_and_round_shapes` guard these values, including the site CSS.
- `settings.conf` carries `settings_version=2`; a file without it (1.1.1 or older) resets `ephemeral` to off once, because 1.1.1 wrote `ephemeral=1` on any settings save.

## New Tab and internal pages

New Tab is inline HTML loaded with `NavigateToString`; no network request renders it. The compact search form is 420 px wide (was 600 px), 46 px tall with 4 px padding, 6 px gaps, a 36 px input/button height and a 14 px thin input font; the 17 px mark, placeholder and 13 px button label share one vertical center, so the text is centered in the pill. The centered New Tab field has no `autofocus`; the top address bar gets focus on startup, New Tab creation and tab activation (`focus_address`, `controller_move_focus`), so the caret lands on the compact top field rather than the page field. Only DuckDuckGo is used; `!gh`, `!w`, `!yt`, `!so`, `!npm`, `!crates`, `!mdn`, `!aw`, `!osm`, `!ddg` navigate locally and all other `!x` text searches DuckDuckGo. `alice:bookmarks`, `alice:history`, `alice:settings` work from the address bar. Find-in-page injects a closed-shadow rounded bar; `--find-check` drives its real listeners.

## Filter engine

`scripts/update-filters.sh` compiles uBlock Origin, EasyPrivacy and EasyList into `crates/alice-core/assets/blocklist.txt`:

- Host rules (`||host^`) — 102,725 total (hand-curated plus generated trackers/ads, refreshed 2026-12-22).
- Strictness: only host-scope rules (`$all`, `$doc`, `$important`, `$third-party`, `$3p`) are kept; path/resource/domain/redirect/CSP/removeparam rules and `@@` exceptions are skipped, not widened.
- Cosmetic: 12 generic selectors and 1,899 `domain##selector` site rules, plain CSS only (procedural selectors skipped, 512 selectors/host cap, 128 KiB CSS budget, injected after commit).
- Sections (`! [trackers]`, `! [ads]`, `! [cosmetic-site]`) carry the block reason.

Lookup walks suffixes against a flat map with a two-label gate; no regex or per-request allocation. Document requests pass ad/tracker rules so deliberate navigation works; telemetry is refused at every type. Parsed once per process into a shared `Arc`; measured 110.8 ms for 102,725 hosts.

## WebView2 hardening and interception

`WebResourceRequested(*)` sends every subresource through `Session::intercept`; refused requests receive a synthetic 403 without a connection. Top-level `NavigationStarting` cancels and re-navigates when HTTPS upgrade or tracking removal rewrites the URL; blocked documents get a local policy page. Allowed requests get `DNT: 1`, `Sec-GPC: 1`, all `Sec-CH-*` and `x-client-data` removed, and cross-site `Referer` blanked (Chromium omits it on the wire). `scripts/test-headers.ps1` asserts this on a raw socket.

First-party YouTube ad requests cannot be stopped by host rules, so the engine refuses `youtube.com`, `youtube-nocookie.com` and `youtubei.googleapis.com` ad paths (`/youtubei/v1/player/ad_break`, `/api/stats/ads`, `/get_midroll_info`, `/pagead/...`) for non-document requests when **Block ads** is on. `ICoreWebView2::AddScriptToExecuteOnDocumentCreated` also registers `crates/alice-app/assets/youtube-ads.js` before page scripts run. The script returns on non-YouTube hosts; on YouTube pages it wraps `fetch`, `XMLHttpRequest`, `JSON.parse` and the `ytInitialPlayerResponse`, `ytInitialData` and `ytInitialReelWatchSequenceResponse` setters, and recursively removes `adPlacements`, `playerAds`, `adSlots`, `adBreakHeartbeatParams` and Shorts ad entries. Each registration carries a per-tab controller generation so a late callback cannot attach an old id to a rebuilt tab; duplicate ids are removed at once. The completion-handler id lets the settings toggle remove or re-register the script for each tab, and open YouTube tabs reload so the change applies immediately.

Environment switches disable background networking/mode, component updates, background extensions, crash upload, pings, field trials, sync, domain reliability, phishing lookups, Privacy Sandbox, ad topics, attribution, Edge identity/shopping/on-ramp, and web notifications (`--disable-notifications`); force dark mode; `en-US`; refuse OS SSO. Settings disable web messages, script dialogs, host objects, password autofill, SmartScreen checks; permissions are denied.

## Request path, painting and shortcuts (1.1.7)

- **Cached tab host:** `Tab.host` stores the lowercased host; `Tab::set_url` replaces the URL and host together in `navigate_url`, the HTTPS/strip rewrite branch, `refresh_internal_page` and `EVENT_SOURCE_CHANGED`. `EVENT_WEB_RESOURCE` and `EVENT_NAVIGATION_COMPLETED` use it instead of parsing the tab URL on every subresource; `subresource_policy` no longer repeats `session.set_top_level` per request. A background `new_tab` calls `layout(app)` so the address EDIT matches the new field width.
- **Header shaping without per-request wide strings:** `webview2::web_resource_shape` uses thread-local `WIDE_HEADER_NAMES` / `WIDE_HEADER_VALUES` caches (`with_wide_name`, `with_wide_value`), and `canonical_header` is a static match table. `every_plan_header_has_a_cached_canonical_name` checks all removed and set header names.
- **Non-ASCII query safety:** `privacy::is_tracking_param` compares bytes (`name.as_bytes()[..4]` against `b"utm_"`) instead of slicing `name[..4]`, which could panic inside a multi-byte UTF-8 character. `non_ascii_query_names_do_not_panic` covers three cases.
- **Painting:** the main window uses `WS_CLIPCHILDREN`, so parent `WM_PAINT` stops at the WebView2 surface and address EDIT.
- **Registry work:** `reg_string` reads existing HKCU values with `RegQueryValueExW` and skips `RegSetValueExW` when the value already matches; `register_default_browser()` runs after the single-instance guard so a forwarded second launch does not touch the registry.

## Shell integration and device pages (1.1.6)

- **Default browser candidate:** `register_default_browser()` writes per-user `HKCU\Software\Clients\StartMenuInternet\Alice\Capabilities` (URL associations `http`/`https` and `.htm/.html/.shtml/.xht/.xhtml` to `AliceHTML`), the `AliceHTML` class and `RegisteredApplications\Alice`. The installer writes the same keys. Settings → **Set default** and the Main Menu row open `ms-settings:defaultapps?registeredAppUser=Alice`; Windows 11 only lets the user confirm the default there.
- **Second-instance links:** a second Alice sends its resolved URL to the running window with `WM_COPYDATA` (`forward_url`) and exits; the running window opens a new tab.
- **Tab audio:** raw `ICoreWebView2_8` adds `IsDocumentPlayingAudioChanged` / `IsMutedChanged` events (slots 81/85) and `get_IsMuted`/`put_IsMuted`/`get_IsDocumentPlayingAudio` (83/84/87). The speaker icon appears on audible or muted tabs; clicking it mutes or unmutes that tab only.
- **WebHID/WebUSB/WebSerial choosers:** WebView2 159 shows native choosers for `navigator.hid.requestDevice`, `navigator.usb.requestDevice` and `navigator.serial.requestPort`. The chooser is a separate window owned by Alice's window; while it has the foreground, `idle_tick` treats Alice as foreground (`GetWindow(fg, GW_OWNER) == app.hwnd`). Without this, full rest hid the controller, the chooser closed and `requestDevice` resolved with no devices. Verified live with a real mouse, plus HID/USB/serial choosers in an iframe.
- **Auto-update:** `is_installed_build()` compares paths case-insensitively; `http_get` follows only HTTPS redirects (`WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP`) so a GitHub download cannot downgrade to HTTP.

## Auto-update (Windows installed build)

`update.rs` uses WinHTTP + GitHub `releases/latest`, semver compare and pure-Rust SHA-256 against `SHA256SUMS.txt`.

- Runs in a worker thread, 3 s after startup, then every 6 h. No blocking of the UI.
- If a newer release exists and the build is an installed build (`%LOCALAPPDATA%\Alice\App\Alice.exe`), downloads `Alice-Setup.exe` to `<data>/update`, verifies SHA-256 against `SHA256SUMS.txt`, writes `Alice-Setup.part` then renames it, and records `ready.txt`.
- `<data>/update/update.log` receives timestamped lines for each check, availability, download step, checksum mismatch, ready size + SHA-256, install trigger and helper start errors.
- Installs after 4 s of full rest or on exit: `install_and_restart` writes a hidden PowerShell helper to `<data>/update/install-update.ps1`. It waits up to 60 s for Alice to exit, runs Setup with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /TASKS=desktopicon`, logs every step to `install.log`, relaunches Alice even when Setup fails, and removes the setup only after exit code 0.
- Verified end-to-end against throwaway newer GitHub releases: rest install and exit install both exited 0 and relaunched the new version; a setup that exited 7 logged `setup failed with code 7` and relaunched the old version; a bad checksum logged `setup checksum does not match` and did not install.
- `--update-check` writes `update-check.txt` and exits; `ALICE_NO_UPDATE=1` or `ALICE_DATA_DIR` disables background auto-update.

Logs from a failed update stay on disk in `<data>/update` (`update.log`, `install.log`, `install-update.ps1`, and the setup when installation did not succeed).

## Releases and cross-platform

`.github/workflows/release.yml` (tag `v*`): Windows job tests, builds, packages, verifies, smoke-tests install/uninstall; Linux job tests and builds `Alice-Linux-x86_64.tar.gz`; macOS job runs on `macos-15-intel` (hosted macOS 26 arm64 queues often cancelled after 15 minutes), builds arm64 + x64 and packages two zip archives; publish job merges artifacts, writes sorted `SHA256SUMS.txt`, verifies it, uploads all files and creates/clobbers the GitHub release. `scripts/package-unix.sh` does the archive staging.

`alice-shell` on macOS/Linux finds Helium/Chrome/Chromium/Brave/Edge/Vivaldi, opens `--app=<url>` with `--user-data-dir=<fresh temp profile>`, and falls back to `open` / `xdg-open`. It is a launcher over an installed browser, not a native window host. `alice-app` compiles as a stub on non-Windows for workspace checks.

## Limits

- Rendering/cookies come from WebView2 on Windows (or the launcher's browser on macOS/Linux); storage partition is an engine API only.
- No general scriptlet engine (only the built-in YouTube response filter), procedural cosmetic filters, CNAME uncloaking, path-scoped rules, fingerprint spoofing or third-party-cookie policy beyond the opt-in **Erase session data** switch.
- No vertical tabs, split view, tab groups, sync, password manager, download manager, private window or extensions.
- Windows builds are not code-signed yet ([CODE_SIGNING.md](CODE_SIGNING.md)); no TLS interception; no anonymity network.

## Benchmarks

`cargo run --release -p alice-core --bin alice-bench`. See README for the latest table and host.
