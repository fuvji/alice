# Alice

**The quiet browser.** A Rust policy engine plus a native Windows window that upgrades, strips and filters every request before it leaves the machine.

`alice-core 1.1.9` · codename **Aurora** · Windows native app · macOS/Linux/SteamOS launcher + CLI · [live site](https://alice-nb1tvs.freebuff.site)

## Pieces

| Crate | Role |
| --- | --- |
| `alice-core` | Zero-dependency engine: URL parse, DuckDuckGo-only omnibox, tracking strip, 102,725-host filter, header plan, storage partition, bounded cache. |
| `alice-app` | Native Windows app: Win32 frame, Helium Compact single-row chrome, tabs, address field, bookmarks, settings, raw WebView2 host, auto-updater. Windows-only. |
| `alice-shell` | `alice` CLI/launcher: audit, self-check, stats; opens a Chromium-family app window with a disposable profile on macOS/Linux (system browser fallback). |

## What changed in 1.1.9

- **Solid, smooth chrome shapes** — the top search bar and every rounded chrome fill now draw through GDI+ anti-aliased paths (`icons::fill_round_aa`, `icons::pill`) with true circular end caps instead of GDI region fills, so the pill outline is continuous and clean on focused and unfocused fields. The field border is painted inside the field (1 px normal, 2 px accent on focus), so focus changes colour and weight, never geometry. Tabs, toolbar hover buttons, the overflow chip, new-tab button, zoom pill, zoom stepper and bookmark chips use the same anti-aliased fills. Verified live at 96 DPI: unfocused outline, focused accent ring, menu stepper and toolbar pill in normal and enlarged screenshots.
- **One smart zoom control** — the separate Zoom in, Zoom out and Reset zoom rows are replaced by one **Zoom** row with an inline `− 100% +` stepper. Minus and plus step through 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250 and 300%; the menu stays open while stepping, clicking the percentage resets to 100%, and Left/Right zoom while the row is hovered (Enter resets). A compact `− 125% +` pill appears in the toolbar right before Menu only when zoom is not 100%, hides when the bar is too narrow, resets on its percentage, and re-lays out the chrome when zoom changes. Zoom is remembered per tab across tab switches and view rebuilds. Each controller listens to `ZoomFactorChanged`, so Ctrl+wheel inside the page updates the tab, the toolbar pill and the layout on its own (verified live: Ctrl+wheel raised the pill to 125% and zoomed the page); `Ctrl`+`+`/`-`/`0` use the same steps. At the range ends (25% or 500%) a step never reverses direction. Toolbar and menu share one stepper geometry and painter, and the row has its own magnifier-plus icon. Removed the `ZoomIn`/`ZoomOut` icons and two menu rows.
- **Debloat and size** — `runtime/alice.ico` now stores the 64 px and 128 px frames as PNG as well as 256 px (16–48 px stay 32-bit DIB): the icon drops from 116,768 to 36,628 bytes (−80,140). `alice-app.exe` is **3,282,432 bytes**, down 70,144 bytes (−2.1%) from 1.1.8's 3,352,576 with the new chrome code included. Bookmark hit testing stores only the index and rect per chip instead of cloning the label and host on every paint. Tried `opt-level = "z"` for a further 33,792-byte exe cut, but it made engine benchmarks about twice as slow (URL parse 572 → 915 ns, filter decision 58 → 116 ns, intercept 557 → 1,132 ns), so `opt-level = "s"` stays. Engine bench on this build: bundled parse 100.94 ms, URL parse 556.1 ns, blocked host 58.6 ns, clean host 41.6 ns, intercept rewritten 557.8 ns, clean request 183.5 ns — same range as 1.1.8.
- **Tests and release** — **117 automated tests** pass (36 app, 67 core, 10 engine, 3 shell, 1 doc), including new `zoom_steps_snap_to_standard_levels`, `zoom_pill_is_combined_and_hidden_at_default_zoom` and `menu_zoom_row_has_three_hit_parts`; `scripts/test-rest-wake.ps1` passes 10/10 and `scripts/verify.sh` passes. Local package: `Alice-Portable.exe` **3,282,432 bytes**, `Alice-Setup.exe` **3,219,001 bytes** (1.1.8 local: 3,292,434, −73,433), `Alice-Portable.zip` 2,348,995 bytes, `alice-cli.exe` 2,843,648 bytes. Published 1.1.9 assets (all 7 verified against `SHA256SUMS.txt`): `Alice-Portable.exe` **3,274,752 bytes** (1.1.8: 3,346,432, −71,680, −2.1%), `Alice-Setup.exe` 3,174,666 (1.1.8: 3,247,649, −72,983, −2.2%), `Alice-Portable.zip` 2,259,851 (1.1.8: 2,253,240), `alice-cli.exe` 2,840,064, Linux 1,066,341, macOS arm64 1,065,327, macOS x64 1,058,766. All 9 icon frames load with `LoadImageW` (16–256 px). Builds remain unsigned (see [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md)).

## What changed in 1.1.8

- **YouTube video ads blocked** — host rules cannot stop YouTube's first-party ad traffic, so 1.1.8 adds three layers. The engine refuses first-party ad endpoints (`/youtubei/v1/player/ad_break`, `/api/stats/ads`, `/get_midroll_info`, `/pagead/...`) for subresources while **Block ads** is on. A YouTube-only script is registered with `AddScriptToExecuteOnDocumentCreated` before page scripts run; it wraps `fetch`, `XMLHttpRequest`, `JSON.parse` and the inline `ytInitialPlayerResponse`/`ytInitialData`/`ytInitialReelWatchSequenceResponse` setters, and removes `adPlacements`, `playerAds`, `adSlots`, `adBreakHeartbeatParams` and Shorts ad entries from player JSON. Twenty more plain CSS selectors hide player ad overlays, skip buttons, companion and promoted slots (1,899 site cosmetic rules). The script is only registered while **Block ads** is on; toggling the setting removes or re-adds it per tab and reloads open YouTube tabs so the change applies at once. A 22-case JavaScript harness is committed at `scripts/test-youtube-js.mjs` and runs in `scripts/verify.sh` and CI.
- **Verified live on YouTube** — baseline 1.1.7 left `adPlacements`, `playerAds` and `adBreakHeartbeatParams` in `ytInitialPlayerResponse`; 1.1.8 removed all three, exposed the wrapped `fetch`/`XMLHttpRequest` and accessor, started the main video at 5.2 s with no ad UI and no `ad-created` player class, and a related-video SPA navigation played normally. A 22-case JavaScript harness covers fetch, URL-object fetches, XHR (JSON and text), `JSON.parse`, inline data, Shorts ad entries, `youtube-nocookie.com` embeds, non-YouTube hosts and non-JSON bodies.
- **Tests, size and release** — 114 automated tests plus the 22-case JS harness pass, `scripts/test-rest-wake.ps1` passes 10/10 and `scripts/verify.sh` passes. Published 1.1.8 assets (all 7 verified against `SHA256SUMS.txt`): `Alice-Portable.exe` **3,346,432 bytes**, `Alice-Setup.exe` 3,247,649, `Alice-Portable.zip` 2,253,240, `alice-cli.exe` 2,840,064. Local package: `Alice-Portable.exe` 3,352,576, `Alice-Setup.exe` 3,292,434, `Alice-Portable.zip` 2,342,134, `alice-cli.exe` 2,843,648 bytes. Server-stitched ads (SSAI) and changed response shapes are not covered; see [CHANGELOG.md](CHANGELOG.md) for checksums.

## What changed in 1.1.7

- **Fresh filter lists (2026-12-22)** — `scripts/update-filters.sh` regenerated uBlock Origin, EasyList and EasyPrivacy rules: **102,725 host rules** (was 102,316, +409), 12 generic cosmetic selectors and 1,879 site cosmetic rules, 0 skipped, 104,430 lines. The bundled list is 9,184 bytes larger in git (LF line endings).
- **Crash fix for non-ASCII query parameters** — `privacy::is_tracking_param` sliced `name[..4]` to test the `utm_` prefix. A query parameter name with a multi-byte UTF-8 character across byte 4 (for example `aéé=1` or `中文=1`) panicked the engine. The check now compares bytes (`as_bytes()[..4].eq_ignore_ascii_case(b"utm_")`). Added `non_ascii_query_names_do_not_panic` with three such URLs.
- **Request hot path** — each tab now caches its lowercased host (`Tab.host`), updated together with the URL through `Tab::set_url` on navigation, rewrite, source change and internal pages, so `EVENT_WEB_RESOURCE` and `EVENT_NAVIGATION_COMPLETED` no longer parse the tab URL for every subresource. `subresource_policy` no longer calls `session.set_top_level` on each request (the top-level navigation already sets it). Header shaping now uses thread-local static wide names and values instead of allocating strings on every request, and `canonical_header` is a static table; a unit test checks every `HEADER_REMOVE_ALL`/`HEADER_SET` name matches its title-case form. Live `test-headers.ps1`, `test-traffic.ps1` and 111 tests pass; engine bench stayed in its usual range (URL parse 564.6 ns, blocked host 58.0 ns, clean host 42.8 ns, intercept rewritten 617.1 ns, clean request 179.8 ns, bundled parse 110.83 ms).
- **Favicon robustness** — bookmark favicons try `https://<host>/favicon.ico`, then `https://www.<host>/favicon.ico` for a bare two-label domain (subdomains keep one request); `valid_ico` validates the full ICO directory and payload bounds, the background worker checks that Windows can load the file at both 16 and 32 px and destroys each test icon, a rejected candidate falls through to the next URL, and an unusable `.part` is removed instead of retrying in a loop. The window thread falls back to a 32 px icon if its exact DPI size is refused, so a worker-approved file is not deleted and refetched. Live: YouTube (2,734 B), GitHub (6,518 B) and Wikipedia (1,150 B) icons cached and drawn; example.com has no icon and keeps its accent dot.
- **UI painting and startup registry work** — the main window now has `WS_CLIPCHILDREN`, so painting the 36 px chrome and bookmarks bar does not draw over the WebView2 surface or the address EDIT (checked in a live screenshot of the toolbar, star, bookmarks bar and page). `reg_string` reads an existing value with `RegQueryValueExW` and skips `RegSetValueExW` when it already matches; default-browser registration now runs after the single-instance mutex guard, so a forwarded second launch does no registry work. Live: second launch forwarded `https://example.org/` and exited in 28 ms with code 0; first instance logged `tab 2 ready · https://example.org/`; registry command keeps the running exe path.
- **Standard tab shortcuts and bookmark middle-click** — `Ctrl+1`…`Ctrl+8` select that tab (clamped to the last tab when fewer exist), `Ctrl+9` selects the last tab, and `Ctrl+PageUp`/`Ctrl+PageDown` cycle tabs like `Ctrl+Tab`; page focus posts a window message and address-bar focus switches directly. Middle-clicking a bookmark opens it in a background tab; `new_tab` calls `layout(app)` in the background branch, so the address EDIT moves with the field when the tab count crosses the width threshold. Added `selected_tab_index` unit test; live: middle-click on the YouTube bookmark opened a background tab (title became YouTube, tab 1 stayed in front); `Ctrl+2` via real input switched to and resumed it.
- **Size, startup, memory and tests** — local package: `Alice-Portable.exe` / `alice-app.exe` **3,342,336 bytes**, `Alice-Setup.exe` 3,288,613 bytes, `Alice-Portable.zip` 2,336,044 bytes, `alice-cli.exe` 2,842,112 bytes. Published 1.1.7 release assets (all verified against `SHA256SUMS.txt`): `Alice-Portable.exe` **3,335,168 bytes** (1.1.6: 3,320,320, +14,848 bytes, +0.45%), `Alice-Setup.exe` 3,243,557 (1.1.6: 3,237,159), `Alice-Portable.zip` 2,248,870 (1.1.6: 2,238,109), `alice-cli.exe` 2,838,528 (1.1.6: 2,828,800). `compare-start.ps1` (8 alternating pairs vs the local 1.1.6 build, 3,431,424 bytes with CRLF list endings): window median 29 ms (baseline 30 ms), New Tab ready 442.5 ms (baseline 435 ms) — within run-to-run noise. `profile-tabs.ps1 -Counts "1,5"`: 1 tab settled 287.0 MB working set / 74.9 MB private / 132.0 MB commit; 5 tabs settled 398.2 / 146.4 / 274.6 MB (11 processes); 5 tabs released 348.8 / 124.2 / 199.8 MB (7 processes, 0 ms/s CPU), the same band as 1.1.6. **111 automated tests** pass (31 app, 66 core, 10 engine, 3 shell, 1 doc); `scripts/test-rest-wake.ps1` passes 10/10; `test-headers`, `test-traffic`, `test-cosmetic`, `test-find`, `test-idle` and `scripts/verify.sh` pass. Builds remain unsigned (see [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md)).

## What changed in 1.1.6

- **Device-access pages fixed** — WebView2 159 shows its own WebHID, WebUSB and WebSerial choosers, but a chooser is a separate window owned by Alice (`Chrome_WidgetWin_2` in `msedgewebview2.exe`). When it took the foreground, Alice's rest governor counted Alice as background, entered full rest, hid the controller and the chooser closed; `requestDevice` resolved with no device. Reproduced on 1.1.5: clicking Request HID logged `session resting` and the page ended at `hid OK 0`. `idle_tick` now also counts a foreground window owned by Alice (`GetWindow(fg, GW_OWNER) == app.hwnd`) as foreground. Verified live on 1.1.6 with a loopback page: the chooser stayed open with no `session resting`, listed `Wireless mouse 8k dongle-L` and `RS7 V2 Ultra`; selecting the mouse and clicking Connect resolved one device (`hid OK 1`). On an iframe test page the HID, USB and serial choosers all opened and stayed open with no rest.
- **Compact bar: 300 px field, star inside, `+` after the last tab** — `FIELD_MAX` is 300 px (was 440), the bookmark star sits inside the right end of the address field (the child EDIT stops before it), the `+` new-tab button follows the last tab or overflow chip directly, and the rest of the bar to the right of `+` is free drag space before Menu. Startup, New Tab creation and tab activation focus the top address bar, not the centered page field (confirmed with `GetGUIThreadInfo`: focused handle is the top EDIT).
- **Bookmark favicons** — each bookmark chip loads `https://<host>/favicon.ico` in a worker thread, validates the ICO header, caches it at `%LOCALAPPDATA%\Alice\icons\<fnv64>.ico`, and draws the 16 px icon with `DrawIconEx`; missing icons keep the accent dot. Verified live with YouTube, GitHub and Wikipedia (`favicons=3` downloaded and drawn). No third-party favicon service; the request goes only to the bookmarked host.
- **Tab mute button** — tabs use raw `ICoreWebView2_8` audio events (`IsDocumentPlayingAudioChanged`, `IsMutedChanged`) and show an 18 px speaker icon left of the close cross on audible or muted tabs; clicking it toggles `put_IsMuted` for that tab only. Verified live with a local tone: `tab 1 audio audible=true muted=false` → click → `muted=true` and `tab 1 muted`.
- **Close X exits at once** — `WM_CLOSE` and closing the last tab call `fast_exit()` (`ExitProcess(0)`), after starting a pending update helper when one is ready. Measured live: a real click on the window Close button removes the window immediately, the process exits in 46–70 ms with a posted `WM_CLOSE`, and 0 WebView2 child processes remain for the test profile.
- **Default browser registration** — Alice writes per-user `StartMenuInternet\Alice\Capabilities`, the `AliceHTML` URL/file class and `RegisteredApplications\Alice` at startup and in the installer; Settings and the Main Menu open Windows Default apps for Alice. Windows 11 requires the user's confirmation there. A second Alice launch forwards its URL to the running window via `WM_COPYDATA`. Verified registry values and live second-instance forwarding (`tab 2 ready · https://example.com/`).
- **Auto-update** — `is_installed_build()` compares paths case-insensitively, WinHTTP follows HTTPS redirects but refuses an HTTPS-to-HTTP downgrade, the startup check starts 3 s after launch and a verified update installs after 4 s of rest (was 10 s) or on exit. Settings shows update status and **Check now**; the Main Menu row becomes **Install update & restart** when a verified setup is ready. `--update-check` reports the latest release.
- **Privacy and bloat** — web notifications are disabled in the engine switches as well as denied by the permission policy; the favicon cache accepts only valid ICO files and stays local; the release profile uses `opt-level = "s"` and trims the app while keeping the engine at about 0.57 µs URL parse and 17–23 M filter decisions/s.
- **Code signing status** — builds remain unsigned because no trusted certificate is available here (see [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md)). `scripts/sign.ps1` signs `Alice.exe`, `alice-cli.exe` and `Alice-Setup.exe` before checksums when `ALICE_SIGN_PFX_BASE64` + `ALICE_SIGN_PFX_PASSWORD` (or `ALICE_SIGN_PFX` / `ALICE_SIGN_SHA1`) is configured; the release workflow passes those secrets. A self-signed certificate would not remove the Windows warning.
- **Size and tests** — `alice-app.exe` is 3,431,424 bytes vs 3,496,960 bytes in 1.1.5 (−65,536 bytes, −1.9%) with all new features; 107 automated tests pass; `scripts/test-rest-wake.ps1` passes 10/10; `scripts/verify.sh` passes.
- **Benchmark against Helium 0.23.4.1 on this PC** — Helium portable (fresh profile, own `--user-data-dir`, same loopback fixture pages) vs Alice 1.1.6: window appears 29 ms median (5 runs) vs 482 ms median (3 runs: 1114 / 426 / 482 ms); one executable is 3.43 MB vs a 425 MB extracted folder. Memory, same process-tree metric: **1 tab settled** Alice 287.2 MB working set / 75.0 MB private / 132.7 MB commit (7 processes) vs Helium 892.8 / 612.5 / 699.5 MB (8 processes; Helium's built-in extension renderer alone was 537.2 MB working set / 504.7 MB private in a separate check); **5 tabs settled** Alice 392.0 / 139.3 / 270.6 MB (11 processes) vs Helium 1105.4 / 678.5 / 820.7 MB (12 processes, 7 renderers); **5 tabs after Alice's hidden-tab release** Alice 341.1 / 116.0 / 190.9 MB (7 processes, 0 ms/s CPU). Alice boot marks in the same build: window 44–59 ms, controller navigated 435–459 ms.

## What changed in 1.1.5

- **Memory and CPU profile with 1, 5 and 15 open tabs** — new `scripts/profile-tabs.ps1` opens real tabs through the UI (Ctrl+T and typed address) against a loopback fixture, uses a fresh profile and `ALICE_NO_REST=1`, and reports process-tree working set, private working set, commit, CPU and a per-role split (app, browser, renderer, GPU, utility, crashpad). On 1.1.4 at awake idle: **1 tab** 287.0 MB working set / 74.6 MB private / 133.1 MB commit (7 processes); **5 tabs** 427.9 / 161.7 / 296.8 MB (11 processes); **15 tabs** 555.5 / 215.8 / 505.3 MB (21 processes); CPU **0 ms/s** in every settled sample. The app process is only about 18 MB commit; one WebView2 renderer per open tab (about 19 MB commit each) drove 268 MB of the 372 MB commit growth from 1 to 15 tabs, so tab renderers were the largest awake-memory contributor.
- **Hidden tabs release their renderer after a long sleep** — a hidden tab still sleeps after 8 s (`TrySuspend`); 30 s after sleep is confirmed (`sleep_since`, not hidden time), it releases its WebView2 view and renderer. The tab keeps its title and address; selecting it builds a fresh view and reloads the page (back/forward history and page state reset on reactivation). Full rest only suspends and never releases; waking from rest restarts hidden sleeping tabs' 30 s awake clock, and a failed rebuild stays queued for retry.
- **1.1.5 measured result (same script, fresh profiles)** — after the release phase: **5 tabs** 334.7 MB working set / 105.2 MB private / 183.2 MB commit (7 processes, 4 released; 1.1.4: 427.9 / 161.7 / 296.8 MB) — **commit −113.6 MB (−38%)** vs 1.1.4, private −56.5 MB, working set −93.2 MB; **15 tabs** 374.9 / 137.4 / 225.1 MB (7 processes, 14 released; 1.1.4: 555.5 / 215.8 / 505.3 MB) — **commit −280.2 MB (−55%)**, private −78.4 MB (−36%), working set −180.6 MB (−33%); renderers 15 → 1 (commit 287.8 → 20.9 MB). **1 tab** is unchanged (131.6 / 75.1 / 287.2 MB settled). CPU is 0 ms/s in every settled and released sample, and all 15 page loads complete. After the fix, the GPU process is the largest single remaining contributor at 15 tabs (108.3 MB commit, 50.4 MB private), then the browser process (52.4 / 43.5 MB). The 1.1.5 changes touch tab lifetime and UI; the engine and startup path are unchanged from 1.1.4.
- **Search bars compact and centered** — the New Tab form is 420 px wide (was 600 px) and 46 px tall with 4 px padding, 6 px gaps, a 36 px button and 17 px mark; placeholder, mark and button text share one vertical center (measured 461 px vs form center 461.5 px at 96 DPI). The native address EDIT is now a centered 18 px text band inside the 28 px field, so its text center matches the field center exactly (measured 47.5 px vs 47.5 px; previously 42.5 vs 47.5), with 10 px left and right margins. The Helium Compact bar caps the address field at 440 px and starts tabs immediately after it; the remaining bar stays free drag space before New Tab, Star and Menu.
- **Main menu like Helium Browser** — the native popup menu is replaced by a custom rounded popup (`app/menu.rs`): 280 px wide, 12 px corners, 28 px rows with 8 px rounded hover surfaces, thin weight-100 labels, 16 px GDI+ line icons on a 24-unit grid, thin separators, right-aligned shortcuts, accent check marks for the three protection toggles, keyboard Up/Down/Enter, Escape, outside click and Alt+F4 dismissal, and focus restore to the browser. Opening the menu keeps the session awake while it is open. **About Alice is removed** (menu item, dialog and command). The new menu and icons cost more than the dialog saved, so the release is lighter through the icon: the 256 px ICO frame is now PNG-compressed (`runtime/alice.ico` 381,038 → 116,768 bytes), so `alice-app.exe` is **3,496,960 bytes vs 3,749,376 bytes in 1.1.4 (−252,416 bytes, −6.7%)** and `Alice-Setup.exe` is about **3.30 MB** (down from 3,555,476 bytes in 1.1.4, about −255 KB, −7.2%). `Alice-Portable.zip` is about flat (about +8 KB) because the PNG frame compresses less than the DIB frame it replaced.
- **Tests and proof** — added `compact_bar_caps_address_width_and_places_tabs_after_it`, `idle_policy_releases_long_hidden_tabs_after_they_sleep`, `idle_policy_resets_hidden_sleep_clock_on_wake_from_rest`, `menu_hit_testing_ignores_padding_separators_and_wide_x` and `menu_keyboard_step_skips_separators_and_wraps`; **105 automated tests pass**. `scripts/test-rest-wake.ps1` passes all 10 checks; a manual test confirmed a released tab rebuilds and reloads when selected.

## What changed in 1.1.4

- **Startup profile against 1.1.2** — alternating back-to-back runs on the same desktop showed 1.1.3 was not slower: 1.1.2 measured 125.5 ms to window / 562.5 ms to New Tab ready and 1.1.3 measured 124 ms / 554.5 ms. The earlier 1.1.3 numbers came from a busier desktop after sequential runs, not from the UI pass. Opt-in `ALICE_TRACE=1` startup marks now record each stage; on 1.1.3 the bundled filter parse blocked 94 ms before the window showed, and WebView2 controller start took about 370–420 ms.
- **Filter parse off the startup path** — `alice-core` gains `Session::new_lazy`; Alice starts a named worker that builds the bundled 102,316-host list while the window and WebView2 start. The first request waits only if the worker has not finished. In three sets of 10 alternating pairs against a clean 1.1.2 build on this desktop, **1.1.4 showed the window at 21–36 ms (1.1.2: 103–146 ms) and New Tab ready at 345.5–517 ms (1.1.2: 408–635 ms)**. In the quietest final set, 1.1.4 measured **21 ms** to window (1.1.2: 103 ms) and **345.5 ms** to New Tab ready (1.1.2: 408 ms). The remaining critical path is WebView2 controller start (about 270–405 ms, depending on desktop load).
- **Reliable and repeatable measurement** — `scripts/measure.ps1` reads the trace log with shared access, so polling cannot drop `tab 1 ready` lines. New `scripts/compare-start.ps1` runs two builds in alternating pairs on the same desktop and reports window, New Tab ready and per-stage medians when the builds log boot marks.
- **Tests** — added `lazy_session_loads_the_bundled_rules_on_first_use`; 100 automated tests pass.
- **1.1.4 measurements** — `scripts/compare-start.ps1 -Pairs 10`, three sets on the same desktop: window 21–36 ms (clean 1.1.2: 103–146 ms), New Tab ready 345.5–517 ms (1.1.2: 408–635 ms); quietest set 21 / 345.5 ms vs 103 / 408 ms. Two `scripts/measure.ps1 -Runs 3 -SampleSeconds 20 -RestSeconds 15` sets on the same desktop: cold start 59–68 ms to window / 537–586 ms to New Tab ready; awake 319.5–328.0 MB working set / 107.0–111.9 MB private / 181.8–185.7 MB commit with 0.781–1.562 ms/s CPU; resting 43.6–54.9 MB working set / 14.6–18.9 MB private / 129.1–168.7 MB commit with 0 ms/s CPU. Foreground held, rest, tab sleep and trim confirmed in all 6 runs.
- Includes 1.1.3: thin weight-100 type, pill and round controls, brighter dim labels, rounded scrollbar and the `macos-15-intel` runner pin.

## What changed in 1.1.3

- **Thin type across the app and site** — native chrome and edit controls use Segoe UI at weight 100 (`UI_FONT_WEIGHT = FW_THIN`). New Tab, the find bar, internal pages and the website use weight 100 with `font-synthesis:none`; no 300–700 weight remains in those surfaces, so headings, labels and values stay light with no faux bold. Windows popup menus, message boxes and title bars keep the system font. Dim small labels use brighter colors so weight 100 stays readable.
- **Round shapes** — the address field and tabs are 14 px pill radii on 28 px controls, bookmark and overflow chips are pills, toolbar and find-bar buttons are circles, and page cards, list rows, the settings row container, stat tiles, the scrollbar and the New Tab search form use 18–20 px or fully round corners. The site mock mirrors the pill address bar, pill tabs and circular toolbar buttons.
- **Release runner pin** — the macOS CI and release jobs use `macos-15-intel`; hosted `macos-latest` (macOS 26 arm64) often waited 15 minutes and was cancelled. The job still cross-builds Apple Silicon and Intel targets.
- **Paint cleanup** — tab painting borrows the title instead of cloning a `String` for every visible tab.
- **1.1.3 measurements** — two sets of 3 runs on a busier desktop: cold start 148–153 ms to window / 578–585 ms to New Tab ready; awake 317.4–319.4 MB working set / 105.0–106.4 MB private / 176.2–182.3 MB commit with 0 ms/s CPU; resting 54.8–55.2 MB working set / 18.7–19.1 MB private / 128.5–128.7 MB commit with 0.78 ms/s CPU. Foreground held, rest, tab sleep and trim confirmed in all 6 runs. The UI pass adds no startup work; cold start measured slower than the 1.1.2 run on this desktop.
- Includes 1.1.2: Helium Compact chrome, tab overflow window, opt-in erase, rest/wake proof.

## What changed in 1.1.2

- **Helium Compact chrome** — one 36 px bar holds Back, Forward, Reload, the address field, inline tabs with the new-tab button, Star and Menu. Controls are 28 px tall with 20 px glyph boxes, 3 px gaps and 8 px corners. Tabs are rounded fills without an underline; a wide active tab and a hovered tab show the close cross. When tabs do not fit at 36 px each, the bar shows a window of tabs around the active tab plus a `+N` overflow chip that cycles to the next tab; the window has a 560×360 minimum client size.
- **Cleaner pages** — New Tab is just the mark, wordmark, rounded-search field and flat Search button. Settings drops the Search and Where sections, internal page shells drop brand crumbs and filler copy, About drops its marketing line, and the blocked page wording is shorter. The address hint is "Search or enter address".
- **Erase session data is off by default** — the profile persists between launches until you turn the switch on in Settings. `Settings::strict()` and the engine test now expect `ephemeral = false`.
- **Permanent rest/wake proof** — `scripts/test-rest-wake.ps1` opens a ticking local page, minimizes Alice until the trace shows `session resting`, `tab 1 sleeping` and `rest trim`, checks that ticks stop, restores and focuses the window, then proves `tab 1 resumed`, `session awake`, counter continuation, a 2.5 s awake hold with no rest, and a second trim after another minimize. `scripts/verify.sh` runs it, and `docs/BUILDING.md` documents it.
- **Crash fix found by the proof** — `fill_round` no longer panics when a minimized window paints a zero-size rect; `paint` also skips an empty client.
- **1.1.2 measurements** — 102 ms to window, 407 ms to New Tab ready; awake idle 309.9 MB working set / 98.8 MB private; resting 54.3 MB / 18.6 MB; CPU 0.78 ms/s awake and 0 ms/s resting; foreground held, rest, tab sleep and trim confirmed in all 3 runs.
- Includes 1.1.1: rest working-set trim, quieter wake, diagnostic auto-update logs, and `scripts/measure.ps1`.

## What changed in 1.1.1

- **Rest that really frees memory** — full rest trims the working set of Alice and every WebView2 child process once all tabs confirm suspension. On the test PC resting working set fell from **278 MB to 56 MB** and private working set from **84 MB to 19 MB**; commit fell from 149 MB to 128 MB. Rest runs on a 1 Hz governor with no COM work for suspended tabs; wake restores 250 ms.
- **Quieter wake** — hovering a resting window or synthetic mouse messages from the minimize animation no longer wake it. Click, key, tab activation, restore or foreground activation wake the active tab in place.
- **Auto-update you can diagnose** — update steps log to `<data>\update\update.log`; the hidden install helper logs to `install.log` and relaunches Alice even when Setup fails. Verified end-to-end against throwaway newer releases for rest installs, exit installs, failed Setup (exit code 7) and bad checksum.
- **Measured, not guessed** — `scripts/measure.ps1` measures real cold start, process-tree memory, commit and CPU awake and resting. 1.1.1: **100 ms** to window and **413 ms** to New Tab ready; awake idle **311 MB** working set / **97 MB** private; resting **56 MB** / **19 MB**; CPU below **0.8 ms/s** in both states.
- Includes 1.1.0: DuckDuckGo only, 102,316 host rules, 1,879 site cosmetic rules, full rest in ≤0.25 s, focused New Tab search, and macOS/Linux/SteamOS downloads.

## Browser

- Win32 + WebView2 native window on Windows 10/11 x64. No Helium/Chrome/Edge window is launched.
- Dark only. One 36 px Helium Compact bar: 28 px Back, Forward, Reload, Star and Menu buttons with thin 20 px GDI+ glyphs, a pill address field (14 px radius, anti-aliased GDI+ outline drawn inside the field, accent focus ring, 300 px maximum width, EDIT text centered in the field, Star inside its right end), inline pill tabs right after the field, the `+` new-tab button directly after the last tab or overflow chip, a compact `− value% +` zoom pill before Menu when zoom is not 100%, a Helium-style rounded Main Menu popup with thin icons, toggle checks (Set as default browser, Check for updates) and one **Zoom** row with an inline `− value% +` stepper, and a native bookmark context menu and editor. About Alice is removed.
- Tabs: **+** directly after the last tab, `Ctrl+T` new; **×**, `Ctrl+W`, middle-click close; the **speaker button** on an audible or muted tab toggles mute for that tab; `Ctrl+Tab` / `Ctrl+Shift+Tab` or `Ctrl+PageUp` / `Ctrl+PageDown` cycle; `Ctrl+1`…`Ctrl+8` select a tab and `Ctrl+9` the last tab; `Ctrl+Shift+T` reopen. `Ctrl+L`/`Ctrl+K` address bar, `Ctrl+F` find, `Ctrl+D` bookmark, `Ctrl+H` history, `Ctrl`+`+`/`-`/`0` or `Ctrl`+wheel zoom (per-tab, steps 50–300%, reset 100%). Middle-click a bookmark to open it in a background tab. Startup, a new tab and tab activation focus the top address bar, not the centered New Tab field.
- Every tab is its own WebView2 controller. Hidden tabs get the low memory target and sleep after 8 s; 30 s after sleep is confirmed the tab releases its WebView2 view and renderer (title and address stay; selecting it rebuilds and reloads the page). Minimised or unfocused puts every controller into full rest on the next tick (≤0.25 s); full rest only suspends, never releases, and waking from rest restarts hidden tabs' asleep clock. While resting, the governor runs at 1 Hz, does no COM work for suspended tabs, and trims the process tree's working set once every tab confirms sleep; no page scripts or wake timer. Click, key or activation wakes the active tab in place.
- Settings (`alice:settings`): protection switches (ads, HTTPS upgrade, tracking strip, referrer, cosmetic hiding, erase session — off by default), Browser section with **Set default** and **Check now** for updates, stats, zoom, history/cache clear. DuckDuckGo is the only engine; the separate Search and Where sections are gone.
- WebView2 hardened with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, ad topics, web notifications and SmartScreen reputation off; permissions denied. WebView2 159 provides the WebHID, WebUSB and WebSerial choosers natively; an owned chooser window counts as Alice foreground, so rest never dismisses it.
- Bookmarks bar appears only when there is at least one bookmark; each chip shows the site's favicon from the local ICO cache (`https://<host>/favicon.ico`, then `https://www.<host>/favicon.ico` for a bare two-label domain, validated at 16 and 32 px before caching). `alice:bookmarks` lists all with Edit/Delete; right-click a chip for Open, Copy, Edit, Delete; middle-click opens it in a background tab.
- Closing the X or the last tab exits at once (`fast_exit`). Alice registers itself as a default-browser candidate in HKCU and opens Windows Default apps from Settings or the menu; Windows 11 needs the user's confirmation there.

## Downloads

Latest release: https://github.com/fuvji/alice/releases/latest

- **Windows x64:** `Alice-Setup.exe` (per-user, shortcuts, uninstaller), `Alice-Portable.exe`, `Alice-Portable.zip`, `alice-cli.exe`.
- **macOS 11+:** `Alice-macOS-arm64.zip` (Apple Silicon), `Alice-macOS-x64.zip` (Intel). Unzip and run `./alice`.
- **Linux x86_64 (glibc):** `Alice-Linux-x86_64.tar.gz`. Extract and run `./alice`. Also works on SteamOS Desktop Mode.
- `SHA256SUMS.txt` covers every file. Windows downloads are not code-signed yet; see [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md) for the signing options and the repository hook (`scripts/sign.ps1`, `ALICE_SIGN_PFX_BASE64` / `ALICE_SIGN_PFX_PASSWORD` or `ALICE_SIGN_SHA1` secrets).

macOS/Linux archives ship the CLI + launcher. It opens an installed Chromium-family browser (Helium, Chrome, Chromium, Brave, Edge, Vivaldi) in `--app` mode with a new disposable profile, or falls back to `open` / `xdg-open`. The native Win32 window is Windows-only.

WebView2 Runtime is required on Windows (included with Windows 10/11). The profile lives at `%LOCALAPPDATA%\Alice\WebView2` and persists between launches. Turn on **Erase session data** (off by default) to wipe it before each normal launch. Bookmarks, history and settings live beside it.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test        # 117 tests
./scripts/build.sh release
./target/release/alice --self-check
./scripts/package.ps1          # Windows dist/ (Inno Setup 6 for setup exe)
./scripts/install.ps1          # per-user install + shortcuts
```

Live checks: `scripts/test-find.ps1`, `test-traffic.ps1`, `test-headers.ps1`, `test-idle.ps1`, `test-rest-wake.ps1`, `test-cosmetic.ps1`. `test-rest-wake.ps1` is the permanent full-rest proof (minimize until trim, restore, page resumes and stays awake) and needs an interactive Windows desktop; `scripts/verify.sh` runs it when `powershell.exe` is available.
`cargo run --release -p alice-core --bin alice-bench` measures the engine. `powershell -File scripts/measure.ps1` measures real cold start, app memory and CPU foreground and resting. `powershell -File scripts/profile-tabs.ps1 -Counts "1,5,15"` opens 1, 5 or 15 real tabs (add `-SiteMode same` for one site per tab and `-Json` for machine-readable output, including the `live`, `settled` and `released` awake phases); pass `-Exe <path>` to profile another build. `powershell -File scripts/compare-start.ps1 -BaselineExe <old.exe> -Pairs 10` compares two builds in alternating runs and prints startup stage medians when the builds log boot marks. `ALICE_TRACE=1` writes an opt-in log to the data directory.

## Measured performance

Windows · x86_64 · Rust 1.100.1 · release profile · `alice-bench`, one operation per iteration after warm-up.

| Operation | Time | Throughput |
| --- | ---: | ---: |
| Session create | 67.9 ns | 14.7 M/s |
| Filter decision — blocked host | 58.6 ns | 17.1 M/s |
| Filter decision — clean host | 41.6 ns | 24.0 M/s |
| Filter decision — deep listed host | 68.1 ns | 14.7 M/s |
| URL parse | 556.1 ns | 1.80 M/s |
| Intercept — rewritten navigation | 557.8 ns | 1.79 M/s |
| Intercept — clean subresource | 183.5 ns | 5.45 M/s |
| Header plan — cross-site | 1.4 ns | 718 M/s |
| Cache hit — 2 KiB entry | 89.4 ns | 11.2 M/s |
| Omnibox resolve — search | 411.6 ns | 2.43 M/s |
| Omnibox resolve — bang | 238.5 ns | 4.19 M/s |
| Cosmetic stylesheet — site page | 407.3 ns | 2.46 M/s |
| Bundled filter parse (102,725 hosts) | 100.94 ms | once per process; on a worker during startup |

Numbers move a few percent between runs. Reproduce on your machine.

### App: cold start, memory and CPU

Windows · x86_64 · 16 logical cores · WebView2 159.0.4402.72 · median of 3 runs each for 1.1.2 and 1.1.1, 2 runs for 1.1.0. Each run uses a fresh temporary profile; memory sums Alice and its WebView2 child processes. Reproduce with `powershell -File scripts/measure.ps1 -Runs 3 -SampleSeconds 20 -RestSeconds 15`.

| Measurement | 1.1.0 | 1.1.1 | 1.1.2 |
| --- | ---: | ---: | ---: |
| Cold start — window / New Tab ready | 112 / 446 ms | 100 / 413 ms | 102 / 407 ms |
| Awake idle (`ALICE_NO_REST=1`) — working set | 310.8 MB | 311.4 MB | 309.9 MB |
| Awake idle (`ALICE_NO_REST=1`) — private working set | 97.0 MB | 97.2 MB | 98.8 MB |
| Awake idle (`ALICE_NO_REST=1`) — commit | 171.8 MB | 175.8 MB | 175.2 MB |
| Resting — working set | 278.0 MB | 55.9 MB | 54.3 MB |
| Resting — private working set | 84.4 MB | 19.3 MB | 18.6 MB |
| Resting — commit | 148.8 MB | 127.7 MB | 191.9 MB |
| Resting — CPU | 1.56 ms/s | below 0.8 ms/s | 0 ms/s |

Working set is physical memory in use, including shared pages; private working set is unique physical memory; commit is private virtual memory committed. Windows counts process CPU in 15.6 ms ticks: for 1.1.1 no CPU tick appeared in any 15–20 s awake or resting sample (below 0.8 ms/s); 1.1.2 measured 0.78 ms/s awake (3 ticks in 60 s) and 0 ms/s resting. 1.1.0 rested at 4 Hz; 1.1.1 and 1.1.2 rest at 1 Hz and trim working sets once all tabs confirm suspension. Resting commit in 1.1.2 was higher (191.9 MB) while working set fell further; commit depends on WebView2's suspended-page bookkeeping.

The awake sample uses `ALICE_NO_REST=1`, the app's built-in foreground-like hold, so a desktop focus change on the test PC cannot sleep Alice mid-sample; memory and CPU are measured on the real Alice and WebView2 process tree. The resting sample uses no switch and is minimized normally. Alice 1.1.3 was measured twice with the same 3-run command on a busier desktop: cold start 148–153 ms to window and 578–585 ms to New Tab ready; awake 317.4–319.4 MB working set, 105.0–106.4 MB private, 176.2–182.3 MB commit, 0 ms/s CPU; resting 54.8–55.2 MB working set, 18.7–19.1 MB private, 128.5–128.7 MB commit, 0.78 ms/s CPU (one 15.6 ms tick over 60 s). Resting commit fell back near the 1.1.1 level. Foreground held, rest, tab sleep and trim succeeded in all 6 runs. Cold start measured slower than the earlier 1.1.2 run on this desktop, but alternating back-to-back runs later showed 1.1.3 was not slower than 1.1.2; the difference came from desktop load. Alice 1.1.4 starts the bundled filter parse on a worker and loads it lazily in the session. In three sets of 10 alternating pairs on the same desktop, 1.1.4 measured **21–36 ms** to window and **345.5–517 ms** to New Tab ready; the clean 1.1.2 build measured **103–146 ms** and **408–635 ms** in the same pairs. The quietest final set measured 21 ms to window and 345.5 ms to New Tab ready (1.1.2: 103 / 408 ms). Two 3-run `measure.ps1` sets on 1.1.4 measured 59–68 ms to window and 537–586 ms to New Tab ready; awake 319.5–328.0 MB working set, 107.0–111.9 MB private, 181.8–185.7 MB commit, 0.781–1.562 ms/s CPU; resting 43.6–54.9 MB working set, 14.6–18.9 MB private, 129.1–168.7 MB commit, 0 ms/s CPU. Foreground held, rest, tab sleep and trim succeeded in all 6 runs.

### App: 1, 5 and 15 open tabs

Windows · x86_64 · WebView2 159.0.4402.72 · `scripts/profile-tabs.ps1 -Counts "1,5,15"`, mixed site per tab (`127.0.0.1`), fresh profile per run, `ALICE_NO_REST=1`, awake idle after hidden tabs settle. Baseline is the installed 1.1.4 build; 1.1.5, 1.1.6 and 1.1.7 are release builds. Memory sums Alice and its WebView2 process tree; CPU is process CPU over a 3 s sample.

| Open tabs | Build / phase | Processes | Working set | Private working set | Commit | CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 1.1.4 settled | 7 | 287.0 MB | 74.6 MB | 133.1 MB | 0 ms/s |
| 1 | 1.1.5 settled | 7 | 287.2 MB | 75.1 MB | 131.6 MB | 0 ms/s |
| 1 | 1.1.6 settled | 7 | 287.2 MB | 75.0 MB | 132.7 MB | 0 ms/s |
| 5 | 1.1.4 settled | 11 | 427.9 MB | 161.7 MB | 296.8 MB | 0 ms/s |
| 5 | 1.1.5 live | 11 | 340.3 MB | 111.3 MB | 264.9 MB | 5.2 ms/s |
| 5 | 1.1.5 released (4 tabs) | 7 | 334.7 MB | 105.2 MB | 183.2 MB | 0 ms/s |
| 5 | 1.1.6 settled (4 asleep) | 11 | 392.0 MB | 139.3 MB | 270.6 MB | 5.2 ms/s |
| 5 | 1.1.6 released (4 tabs) | 7 | 341.1 MB | 116.0 MB | 190.9 MB | 0 ms/s |
| 1 | 1.1.7 settled | 7 | 287.0 MB | 74.9 MB | 132.0 MB | 0 ms/s |
| 5 | 1.1.7 settled (4 asleep) | 11 | 398.2 MB | 146.4 MB | 274.6 MB | 0 ms/s |
| 5 | 1.1.7 released (4 tabs) | 7 | 348.8 MB | 124.2 MB | 199.8 MB | 0 ms/s |
| 15 | 1.1.4 settled | 21 | 555.5 MB | 215.8 MB | 505.3 MB | 0 ms/s |
| 15 | 1.1.5 live | 21 | 532.1 MB | 205.1 MB | 502.9 MB | 5.2 ms/s |
| 15 | 1.1.5 released (14 tabs) | 7 | 374.9 MB | 137.4 MB | 225.1 MB | 0 ms/s |

On 1.1.4 with 15 tabs, renderers were 15 processes at 287.8 MB commit (about 19 MB each), the GPU process 116.8 MB, the browser process 56.8 MB and Alice's own app process about 19 MB. After the release phase, 1.1.5 runs one renderer (20.9 MB commit), GPU 108.3 MB, browser 52.4 MB, app 19.3 MB, two utility processes 20.7 MB and crashpad 3.5 MB. Full role-by-role output is printed by the script. The `live` CPU sample is 5.2 ms/s while the newly opened fixture pages finish settling; settled and released CPU is 0 ms/s.

## Tests

`cargo test --workspace --release` — 117 automated tests: 67 core unit, 10 engine integration, 36 native app (Windows), 3 shell, 1 documentation; `scripts/test-youtube-js.mjs` adds 22 JavaScript cases for the injected YouTube filter. `alice --self-check` adds 16 in-binary checks against the shipped filter set. Six PowerShell proof scripts drive the live WebView2 app: headers, traffic blocking, find-in-page, tab suspend/resume, cosmetic hiding, and full rest → trim → restore → stay awake (`test-rest-wake.ps1`).

## Layout

```
crates/alice-core/   engine + blocklist asset + alice-bench
crates/alice-app/    Win32 app, WebView2 host, pages, icons, update.rs, assets/youtube-ads.js
crates/alice-shell/  alice CLI, audit, macOS/Linux/SteamOS launcher
scripts/             build, package, install, package-unix.sh, proof tests, filter update
site/                single-file dark site with sliders and OS downloads
.github/workflows/   CI, weekly filter refresh, tagged multi-OS release
docs/                ARCHITECTURE.md · PRIVACY.md · BUILDING.md
```

## Honest limits

- WebView2 does the rendering and owns the cookie jar; Alice is the policy layer and chrome around it.
- Ad blocking matches 102,725 host rules plus plain CSS cosmetic rules and the built-in YouTube response filter and first-party ad endpoint blocks; server-stitched ads (SSAI) and changed player response shapes may still appear (no general scriptlet engine, path rules, procedural selectors or CNAME uncloaking). EasyList/Privacy lists are refreshed by `scripts/update-filters.sh`.
- macOS/Linux/SteamOS have no native window host yet: the launcher reuses an installed Chromium-family browser in app mode.
- Auto-update applies to the installed Windows build only. macOS/Linux users update the archive manually.
- No account, sync, password manager, download manager, vertical tabs, split view, tab groups or extension support. Not a Tor replacement; no anonymity network or TLS interception.
- Windows builds are not code-signed yet; SmartScreen can warn on first launch. Signing options and the build hook are in [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md).

Licence: proprietary, see [LICENSE](LICENSE). Privacy notes: [docs/PRIVACY.md](docs/PRIVACY.md).
