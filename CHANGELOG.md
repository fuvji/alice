# Changelog

## Alice 1.1.6 (Aurora)

### Device access, compact chrome, bookmarks and audio
- **Device-access pages fixed:** WebView2 159 shows native WebHID, WebUSB and WebSerial choosers, but they are separate `Chrome_WidgetWin_2` windows owned by Alice's window. When the chooser took the foreground, `idle_tick` counted Alice as background, entered full rest, hid the controller and the chooser closed; the page ended with an empty device list. Reproduced on 1.1.5: clicking Request HID logged `session resting` and the page settled at `hid OK 0`. `idle_tick` now counts a foreground window owned by Alice (`GetWindow(fg, GW_OWNER) == app.hwnd`, new `GetWindow` binding) as foreground, so rest waits until the chooser closes. Live loopback test on 1.1.6 without `ALICE_NO_REST`: chooser stayed open, log had no `session resting`, listed `Wireless mouse 8k dongle-L` and `RS7 V2 Ultra`; selecting the mouse and clicking Connect resolved `hid OK 1`. On an iframe test page, HID, USB and serial choosers all stayed open with no rest.
- **Compact bar:** `FIELD_MAX` 440 → 300 px; the bookmark star is inside the right end of the address field (child EDIT stops before it); `+` sits directly after the last tab or overflow chip; free drag space before Menu. Startup, New Tab creation and tab activation focus the top address bar, not the centered New Tab field; `autofocus` is removed from the page input. Focus verified with `GetGUIThreadInfo` (`focusIsEdit=True`); screenshot shows the 300 px pill with the star inside and `+` after the last tab.
- **Bookmark favicons:** new `url_host`, `favicon_file_name`, `favicon_dir`, `favicon_cache_path`, `fetch_favicon_async`, `refresh_favicons` in `app/bookmark_ui.rs`. Favicons are fetched from `https://<host>/favicon.ico` with `update::http_get` in a worker thread, validated by the ICO header, cached at `%LOCALAPPDATA%\Alice\icons\<fnv64>.ico`, loaded with `LoadImageW` and drawn with `DrawIconEx` (`WM_APP_ICONS` triggers a reload). Missing icons keep the accent dot. Verified live with YouTube, GitHub and Wikipedia (`favicons=3 sizes=2734,6518,1150` and logos visible in the screenshot).
- **Tab mute button:** raw `ICoreWebView2_8` audio APIs (`core_is_muted`, `core_set_muted`, `core_is_playing_audio`, `core_add_audio_events`; slots 81/83/84/85/87), tab `audible`/`muted` state and an 18 px speaker glyph left of the close cross when the tab is wide enough and either audible or muted. Live local-tone test: `tab 1 audio audible=true muted=false` → click speaker → `tab 1 audio audible=true muted=true` and `tab 1 muted`; the tab icon changed in the screenshot.
- **Close X exits at once:** `WM_CLOSE` and closing the last tab call `fast_exit()`; it starts the pending update helper when `update_ready` is set on an installed auto-update build, then calls `ExitProcess(0)`. Live tests: real click on the window Close button removed the window immediately and process 4128 was gone with 0 WebView2 children left for that profile; posted `WM_CLOSE` exited in 46–70 ms with 0 children left.
- **Default browser candidate:** `reg_string`, `register_default_browser`, `open_default_apps`, `forward_url` and `fast_exit` added in `app.rs`; `win32.rs` gains registry, `ShellExecuteW`, `ExitProcess`, `DrawIconEx`, `GetWindow` and `WM_COPYDATA`. Startup registers `HKCU\Software\Clients\StartMenuInternet\Alice\Capabilities`, `AliceHTML` associations and `RegisteredApplications\Alice`; the installer writes the same keys. Settings has a Browser section (Set default, Check now) and the menu has **Set as default browser**; both open `ms-settings:defaultapps?registeredAppUser=Alice`. A second instance forwards its URL via `WM_COPYDATA` (live: second process exited, first logged `tab 2 ready · https://example.com/`). Registry values checked after startup.
- **Auto-update:** `is_installed_build()` is case-insensitive; WinHTTP redirect policy stays 1 (refuses HTTPS→HTTP downgrade); startup check delay 8 → 3 s; install after rest 10 → 4 s. Menu row shows **Install update & restart** when a verified update is ready; Settings shows update status.
- **Privacy:** `--disable-notifications` added to engine switches; favicon cache is local and ICO-only. `docs/PRIVACY.md` updated.
- **Signing path:** `scripts/sign.ps1`, `docs/CODE_SIGNING.md`, signing hook in `scripts/package.ps1` (signs app, CLI and setup before `SHA256SUMS.txt`), optional secrets in `.github/workflows/release.yml` and a signature-status step. Binaries stay unsigned until a trusted certificate is configured; self-signed certificates do not remove the Windows warning.

### Size, performance and Helium comparison
- **Binary size:** `opt-level = "s"` replaces `3`; `alice-app.exe` is 3,431,424 bytes vs 3,496,960 bytes in 1.1.5 (−65,536 bytes, −1.9%) with all new features. On this PC the engine bench at `opt-level = "s"`: URL parse 567.9 ns, blocked-host decision 56.8 ns, clean-host decision 42.9 ns, intercept rewritten 584.8 ns, clean request 178.9 ns; `opt-level = "z"` saved only 33,792 bytes more but cut many engine operations to about half speed, so `s` stays.
- **Startup:** `compare-start.ps1` alternating pairs against the same 1.1.6 code built at `opt-level = 3`: current window median 29 ms (min 25, max 36), New Tab ready 436 ms (min 434, max 450); baseline 35 ms / 430 ms. Boot marks in the live probe: window shown 44.4–59.3 ms, controller navigated 435.2–459.6 ms.
- **Helium 0.23.4.1 on this PC** (portable, fresh profile, own `--user-data-dir`, loopback fixture pages, same process-tree metric): window appears 482 ms median (3 runs: 1114 / 426 / 482 ms) vs Alice 29 ms median; portable footprint 425 MB extracted folder vs 3.43 MB exe. **1 tab settled:** Alice 287.2 MB working set / 75.0 MB private / 132.7 MB commit (7 processes, 0 ms/s CPU) vs Helium 892.8 / 612.5 / 699.5 MB (8 processes, 0 ms/s CPU; built-in extension renderer alone 537.2 MB working set / 504.7 MB private). **5 tabs settled:** Alice 392.0 / 139.3 / 270.6 MB (11 processes) vs Helium 1105.4 / 678.5 / 820.7 MB (12 processes, 7 renderers). **5 tabs after Alice's hidden-tab release:** Alice 341.1 / 116.0 / 190.9 MB (7 processes, 0 ms/s CPU). Alice's own 5-tab release result was 183.2–190.9 MB commit across runs.
- **Tests:** 107 automated tests pass (28 app, 65 core, 10 engine, 3 shell, 1 doc); `scripts/test-rest-wake.ps1` passes 10/10; `scripts/verify.sh` passes.

## Alice 1.1.5 (Aurora)

### Memory profile and tab renderer release
- **Profile with 1, 5 and 15 open tabs:** new `scripts/profile-tabs.ps1` opens real tabs through the UI (Ctrl+T, typed address), serves a loopback fixture, uses a fresh profile with `ALICE_NO_REST=1` and reports working set, private working set, commit, CPU and a per-role split (app, browser, renderer, GPU, utility, other) for `live`, `settled` and `released` awake phases. Mixed site per tab is the default; `-SiteMode same` uses one site; `-Json` gives machine-readable output.
- **What drove awake memory in 1.1.4 (installed build, awake idle):** 1 tab 287.0 MB working set / 74.6 MB private / 133.1 MB commit (7 processes); 5 tabs 427.9 / 161.7 / 296.8 MB (11 processes); 15 tabs 555.5 / 215.8 / 505.3 MB (21 processes). CPU was 0 ms/s in every settled sample. The app process was only about 18 MB commit; one renderer per open tab (about 19 MB commit each) made up 268 MB of the 372 MB commit growth from 1 to 15 tabs, with the GPU (+70 MB commit) and browser (+28 MB) next. Tab renderers were the largest awake-memory contributor.
- **Fix — release long-sleeping hidden tabs:** a hidden tab still gets the low memory target and sleeps via `TrySuspend` after 8 s; 30 s after sleep is confirmed (`sleep_since`, `RELEASE_AFTER_MS`, so about 38 s hidden), Alice releases its WebView2 view and renderer process. The tab keeps its title and address; selecting it rebuilds the view and reloads the URL. Back/forward history and page state reset on reactivation. Full rest only suspends and never releases; `wake_rest` restarts the 30 s asleep clock of hidden sleeping tabs through `reset_hidden_sleeps`, so resting time never releases a view. `rebuilding` blocks duplicate rebuild requests and `discarded` stays set until the controller callback succeeds, so a failed rebuild can be retried by the next activation.
- **Measured result on 1.1.5 (same script, fresh profiles):** 5 tabs with 4 released: 334.7 MB working set / 105.2 MB private / 183.2 MB commit, 7 processes (1.1.4: 427.9 / 161.7 / 296.8) — commit −113.6 MB (−38%), private −56.5 MB, working set −93.2 MB. 15 tabs with 14 released: 374.9 / 137.4 / 225.1 MB, 7 processes (1.1.4: 555.5 / 215.8 / 505.3) — commit −280.2 MB (−55%), private −78.4 MB (−36%), working set −180.6 MB (−33%). Renderers went from 15 processes at 287.8 MB commit to 1 at 20.9 MB. 1 tab is unchanged (131.6 / 75.1 / 287.2 MB settled). CPU stayed 0 ms/s in all settled and released samples (5.2 ms/s in the live phase while fixture pages finish settling); all page loads completed. Remaining largest single contributor at 15 tabs: GPU process 108.3 MB commit / 50.4 MB private, then browser 52.4 / 43.5 MB. The engine and startup path are unchanged from 1.1.4.
- **Proof and tests:** added `idle_policy_releases_long_hidden_tabs_after_they_sleep` and `idle_policy_resets_hidden_sleep_clock_on_wake_from_rest`; `scripts/test-rest-wake.ps1` passes all 10 checks; a manual two-tab test confirmed a released tab rebuilds and reloads when selected.

### Compact search and Helium-style menu
- **Centered address text:** single-line EDIT controls draw text from their top edge, so the toolbar EDIT was 5 px high in its 28 px field (text center 42.5 px vs field center 47.5 px at 96 DPI). The EDIT is now a centered 18 px text band and the parent paints the full rounded field behind it; left and right margins are both 10 px. Measured after the fix: text center 47.5 px = field center 47.5 px.
- **Compact New Tab search:** form width is 420 px (was 600 px), 46 px tall, 36 px button/input height, 4 px padding, 6 px gaps, 14 px left padding, 17 px mark and 14 px thin input type; placeholder, mark and button text align on the same center (text 461 px, button 461.5 px, form 461.5 px).
- **Helium Compact bar:** address field capped at 440 px with tabs immediately after it, so tabs no longer float at the right edge and the bar stays dense; New Tab, Star and Menu remain right-aligned. Added a unit test for the capped width, tab placement and New Tab position.
- **Helium-style Main Menu:** native popup menu replaced with a custom rounded popup (`crates/alice-app/src/app/menu.rs`): 280 px wide, 12 px corners, 6 px padding, 28 px rows with 8 px rounded hover surfaces, thin weight-100 labels, 16 px GDI+ line icons (24-unit grid), thin separators in four sections, right-aligned shortcuts, accent check marks on the three protection toggles, Up/Down/Enter/Escape/outside click/Alt+F4 handling, press-and-release on the same row with x bounds, focus restore and keep-awake while open. Verified hover, keyboard selection, toggle persistence (`block_ads=0` saved), Escape focus return and outside-click close.
- **About Alice removed and release made lighter:** menu item, `show_about`, `MENU_ABOUT` and the about command are gone. The new menu and icons cost more than the dialog saved, so the release is lighter through the icon: `scripts/make-icon.ps1` now stores the 256 px ICO frame as PNG while the smaller frames stay 32-bit DIB, cutting `runtime/alice.ico` from 381,038 to 116,768 bytes. Result: `alice-app.exe` is 3,496,960 bytes vs 3,749,376 bytes in 1.1.4 (−252,416 bytes, −6.7%) and `Alice-Setup.exe` is about 3.30 MB (down from 3,555,476 bytes, about −255 KB, −7.2%). `Alice-Portable.zip` is roughly flat (about +8 KB) because the PNG frame compresses less than the DIB frame it replaced.

### Tests
- Added `compact_bar_caps_address_width_and_places_tabs_after_it`, `idle_policy_releases_long_hidden_tabs_after_they_sleep`, `idle_policy_resets_hidden_sleep_clock_on_wake_from_rest`, `menu_hit_testing_ignores_padding_separators_and_wide_x` and `menu_keyboard_step_skips_separators_and_wraps`; 105 automated tests pass.

## Alice 1.1.4 (Aurora)

### Startup profiling and filter prefetch
- **Profile of 1.1.3 against 1.1.2:** back-to-back alternating runs on the same desktop showed no 1.1.3 slowdown: 1.1.2 measured 125.5 ms to window and 562.5 ms to New Tab ready; 1.1.3 measured 124 ms and 554.5 ms. The earlier 1.1.3 slowdown came from desktop load during sequential runs, not from the UI change.
- **Stage timing:** opt-in `ALICE_TRACE=1` boot marks showed the 102,316-host filter parse blocked startup for about 94 ms before the window appeared, while WebView2 controller creation took about 370–420 ms.
- **Lazy session and background prefetch:** `alice-core` adds `Session::new_lazy`; the app builds the bundled filter list on a named worker while the window and WebView2 start, and the first request waits only if the worker has not finished. Three `scripts/compare-start.ps1 -Pairs 10` sets against a clean 1.1.2 build: window **21–36 ms** (1.1.2: 103–146 ms), New Tab ready **345.5–517 ms** (1.1.2: 408–635 ms). The quietest final set: 1.1.4 **21 ms** to window and **345.5 ms** to New Tab ready; 1.1.2 103 ms and 408 ms. The remaining critical path is WebView2 controller start (about 270–405 ms depending on desktop load).
- **Measurement fixes:** `scripts/measure.ps1` now reads the trace log with shared access so polling cannot drop `tab 1 ready`; new `scripts/compare-start.ps1` runs two builds in alternating pairs and reports stage medians. Two `scripts/measure.ps1 -Runs 3 -SampleSeconds 20 -RestSeconds 15` sets on the same desktop: cold start 59–68 ms to window / 537–586 ms to New Tab ready; awake 319.5–328.0 MB working set / 107.0–111.9 MB private / 181.8–185.7 MB commit / 0.781–1.562 ms/s CPU; resting 43.6–54.9 MB working set / 14.6–18.9 MB private / 129.1–168.7 MB commit / 0 ms/s CPU. Foreground held, rest, tab sleep and trim confirmed in all 6 runs.
- **Tests:** added `lazy_session_loads_the_bundled_rules_on_first_use`; 100 automated tests pass.

## Alice 1.1.3 (Aurora)

### Thin type and round shapes
- **Thin type across the app and site:** native chrome and edit controls use Segoe UI at weight 100 (`UI_FONT_WEIGHT = FW_THIN`). New Tab, the find bar, internal pages and the website use weight 100 with `font-synthesis:none`; no 300–700 weight remains in those surfaces, so headings, labels and values are light with no faux bold. Windows popup menus, message boxes and title bars keep the system font. Dim small labels use brighter colors so weight 100 stays readable.
- **Round controls:** the address field, tabs, bookmark chips, overflow chip and New Tab search form are pill shapes; toolbar hover buttons and find-bar buttons are circles; bookmark and history rows, the settings row container, stat tiles, the scrollbar and site cards use 18–20 px or fully round shapes. The site mock mirrors the pill address bar, pill tabs and circular toolbar buttons.
- **Tests:** added checks that the native font weight is 100, the field and tab radii equal half the 28 px control height, and embedded pages, the find bar and the site carry weight 100 and pill radii. 99 automated tests pass.

### Release reliability and polish
- **macOS runner pin:** `.github/workflows/release.yml` and `.github/workflows/ci.yml` use `macos-15-intel` instead of `macos-latest`. GitHub-hosted macOS 26 arm64 runners often waited 15 minutes and were cancelled; the Intel macOS 15 image still cross-builds Apple Silicon and Intel targets.
- **Paint cleanup:** tab painting borrows the title string instead of cloning it for each visible tab.
- **1.1.3 measurements:** two sets of 3 runs on a busier desktop: cold start 148–153 ms to window, 578–585 ms to New Tab ready; awake 317.4–319.4 MB working set, 105.0–106.4 MB private, 0 ms/s CPU; resting 54.8–55.2 MB working set, 18.7–19.1 MB private, 128.5–128.7 MB commit, 0.78 ms/s CPU. Foreground held, rest, tab sleep and trim succeeded in all 6 runs.

## Alice 1.1.2 (Aurora)

### UI — Helium Compact layout
- **Single 36 px chrome bar:** Back, Forward, Reload, address field, inline tabs with new-tab button, Star and Menu. One pure `chrome_geometry` source drives paint, hit tests, EDIT placement and window layout.
- **Tab overflow:** tabs keep at least 36 px; when more tabs do not fit, a window of tabs around the active tab is shown with a `+N` overflow chip that cycles to the next tab. Each close cross stays inside its own tab and a narrow active tab shows its title, revealing the close cross on hover. The window has a 560×360 minimum client size. Unit tests check bounds, non-overlap, active-tab visibility and hidden counts for widths 300–1600 and 0–40 tabs at 96/120/144 DPI.
- **Smaller, cleaner controls:** 28 px buttons and fields, 3 px gaps, 20 px GDI+ glyph boxes, 8 px corners on the address field, active tab, bookmark chips and menu anchors. Tabs are rounded fills with no underline; the close cross shows on the active or hovered tab. Bookmarks strip is 28 px and still hides until a bookmark exists.
- **Cleaner pages and copy:** New Tab is only the mark, wordmark, rounded search field and flat Search button. Settings drops the Search and Where sections; internal page shells drop brand crumbs and filler copy; About drops its marketing line; blocked-page wording is shorter. Address hint is "Search or enter address".
- **Zero-size paint fix:** `fill_round` guards a zero-size rect and `paint` skips an empty client, fixing a panic when a minimized window paints.
- **Site showcase** now mirrors the compact single-row chrome.

### Privacy default
- **Erase session data is off by default.** The WebView2 profile persists between launches; turn the switch on in Settings to erase it before each normal launch. `Settings::strict()` and the engine test now expect `ephemeral = false`. A legacy `settings.conf` from 1.1.1 without `settings_version=2` resets erase to off once; turning it on in 1.1.2 is saved with `settings_version=2` and honored.

### Proofs and checks
- **New permanent live proof:** `scripts/test-rest-wake.ps1` opens a local ticking page, minimizes the window until `session resting`, `tab 1 sleeping` and `rest trim` appear, checks that ticks stop, restores and focuses the window, and proves `tab 1 resumed`, `session awake`, counter continuation, a 2.5 s awake hold with no rest, and a second trim after another minimize. It handles another desktop window stealing focus.
- `scripts/verify.sh` runs the proof when Windows PowerShell is available; `docs/BUILDING.md`, `docs/ARCHITECTURE.md`, `docs/PRIVACY.md` and `README.md` document it and the new defaults.
- `scripts/test-rest-wake.ps1` needs an interactive Windows desktop, so it runs locally through `scripts/verify.sh`; the GitHub CI and release workflows run the cargo test suite only because hosted runners have no interactive desktop.
- 97 automated tests pass; 1.1.2 measured 102 ms to window, 407 ms to New Tab ready, 309.9 MB awake working set, 54.3 MB resting working set (18.6 MB private), 0.78 ms/s awake CPU and 0 ms/s resting CPU.

## Alice 1.1.1 (Aurora)

### Rest memory and idle
- **Working sets are trimmed in full rest.** Once every tab confirms suspension, Alice trims the working set of its own process and every WebView2 child process. On the test PC (16 logical cores), resting working set fell from **278 MB to 56 MB** and private working set from **84 MB to 19 MB** (foreground stays ~311 MB / 97 MB). Commit fell from 149 MB to 128 MB.
- **Slower rest tick.** Full rest slows the governor from 4 Hz to 1 Hz and skips COM calls for tabs that are already suspended. Wake restores 250 ms.
- **No mouse-move wake.** Hovering a resting window or a synthetic mouse message from the minimize animation no longer wakes it. Click, key, tab activation, restore or foreground activation wake the active tab in place. This removes a rest/awake bounce seen during measurement.

### Auto-update reliability and logs
- **Update log:** `%LOCALAPPDATA%\Alice\update\update.log` records each check, download step, checksum result, verified setup size and SHA-256, install trigger and helper start errors.
- **Install log:** the hidden helper is saved as `update\install-update.ps1` and writes `install.log` (helper start, setup exit code, failure, relaunch result). It relaunches Alice even if Setup fails and keeps the setup file for diagnosis; it removes the setup only after a successful install.
- **Verified end-to-end** on Windows with throwaway newer GitHub releases: both the rest path and the exit path installed `999.0.0`, exited 0, changed the registered version and relaunched. A `999.0.1` setup that exits with code 7 logged `setup failed with code 7` and relaunched the old version; a `999.0.2` release with a bad checksum logged `setup checksum does not match` and did not install. All throwaway releases and tags were deleted afterwards.
- The helper script is written as UTF-8 with a byte-order mark so Windows PowerShell 5.1 reads non-ASCII profile paths correctly. A failed helper launch keeps the verified setup and retries after 60 s instead of discarding it.

### Measurements
- Added `scripts/measure.ps1`: real cold start, process-tree working set, private working set, commit and CPU while foreground-idle and resting, with fresh temporary profiles.
- Alice 1.1.1 on the test PC: cold start **100 ms** to window and **413 ms** to New Tab ready; awake idle (held with `ALICE_NO_REST=1` for a stable sample) **311 MB** working set, **97 MB** private working set, **176 MB** commit; resting **56 MB** working set, **19 MB** private working set, **128 MB** commit. CPU was below the 15.6 ms Windows tick in every 20 s sample, so below **0.8 ms/s** (<0.005% of all cores).

## Alice 1.1.0 (Aurora)

### Downloads — every desktop
- **Windows x64:** `Alice-Setup.exe`, `Alice-Portable.exe`, `Alice-Portable.zip`, `alice-cli.exe`.
- **macOS 11+:** `Alice-macOS-arm64.zip`, `Alice-macOS-x64.zip` — CLI + launcher that opens a Chromium-family browser in app mode with a disposable profile.
- **Linux x86_64 / SteamOS:** `Alice-Linux-x86_64.tar.gz` — same CLI + launcher.
- `SHA256SUMS.txt` covers every file; CI builds, tests and publishes all platforms from a version tag.

### Blocking and search
- Rebuilt the bundled list with **uBlock Origin + EasyList + EasyPrivacy**: **102,316 host rules**, 12 generic and 1,879 site-scoped cosmetic rules (up from 3,657 hosts).
- **DuckDuckGo is the only search engine.** Other engine chips, settings state and `!g`/`!b`/`!sp`/`!bing` bangs are removed; unknown `!bangs` fall through to DuckDuckGo.
- Faster filter parsing on large lists (pre-sized maps, fewer duplicate allocations).

### Speed, rest, auto-update
- **Auto idle:** minimized or unfocused triggers full rest with **no grace period** (first governor tick, ≤0.25 s); hidden tabs get low memory at once and sleep after **8 s** foreground. The visible foreground tab stays rendered, so reading never blanks the page.
- Fixed the rest wake loop caused by synthetic mouse moves when the controller hides; rest now stays quiet, and a real pointer move, click or key wakes the active tab.
- **Auto-update for installed Windows builds:** checks GitHub releases at startup and every 6 h, compares versions, downloads `Alice-Setup.exe`, verifies SHA-256, installs after 10 s of rest or on exit, and restarts. Manual **Check for updates** item in the menu; `--update-check` writes a status file for tests; `ALICE_NO_UPDATE=1` disables it.
- Unit-tested version compare, tag/checksum parsing and SHA-256.

### UI
- New tabs and startup focus the search bar by default, including the New Tab page's own search input.
- Toolbar polish: larger, brighter GDI+ icons; clearer address-bar outline; lighter active tab; the empty bookmarks strip is hidden until a bookmark exists.
- New Tab placeholder is "Search, address, or !bang"; settings shows a single DuckDuckGo row; copy is shorter.

### Website and docs
- Redesigned single-file site: 3-slide showcase carousel with arrows/dots/keyboard/auto-advance, interactive idle-rest slider, OS tabs plus platform cards, and download links for Windows, macOS and Linux/SteamOS.
- Compact README, architecture, privacy and build notes; fresh benchmark table and counts.

## Alice 1.0.0 (Aurora)

First public Windows release: per-user setup, portable app and CLI, uBlock Origin host lists, native Win32 + WebView2 app, bookmarks/history/settings, dark chrome and live proofs for headers, traffic, find, idle and cosmetic rules.
