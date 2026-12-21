# Changelog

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
