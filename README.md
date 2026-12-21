# Alice

**The quiet browser.** A Rust policy engine plus a native Windows window that upgrades, strips and filters every request before it leaves the machine.

`alice-core 1.1.5` · codename **Aurora** · Windows native app · macOS/Linux/SteamOS launcher + CLI · [live site](https://alice-nb1tvs.freebuff.site)

## Pieces

| Crate | Role |
| --- | --- |
| `alice-core` | Zero-dependency engine: URL parse, DuckDuckGo-only omnibox, tracking strip, 102,316-host filter, header plan, storage partition, bounded cache. |
| `alice-app` | Native Windows app: Win32 frame, Helium Compact single-row chrome, tabs, address field, bookmarks, settings, raw WebView2 host, auto-updater. Windows-only. |
| `alice-shell` | `alice` CLI/launcher: audit, self-check, stats; opens a Chromium-family app window with a disposable profile on macOS/Linux (system browser fallback). |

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
- Dark only. One 36 px Helium Compact bar: 28 px Back, Forward, Reload, Star and Menu buttons with thin 20 px GDI+ glyphs, a pill address field (14 px radius, accent focus ring, 440 px maximum width, EDIT text centered in the field), inline pill tabs right after the field with the close cross on the active or hovered tab, a Helium-style rounded Main Menu popup with thin icons and toggle checks, and a native bookmark context menu and editor. About Alice is removed.
- Tabs: **+**, `Ctrl+T` new; **×**, `Ctrl+W`, middle-click close; `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle; `Ctrl+Shift+T` reopen. `Ctrl+L`/`Ctrl+K` address bar, `Ctrl+F` find, `Ctrl+D` bookmark, `Ctrl+H` history.
- Every tab is its own WebView2 controller. Hidden tabs get the low memory target and sleep after 8 s; 30 s after sleep is confirmed the tab releases its WebView2 view and renderer (title and address stay; selecting it rebuilds and reloads the page). Minimised or unfocused puts every controller into full rest on the next tick (≤0.25 s); full rest only suspends, never releases, and waking from rest restarts hidden tabs' asleep clock. While resting, the governor runs at 1 Hz, does no COM work for suspended tabs, and trims the process tree's working set once every tab confirms sleep; no page scripts or wake timer. Click, key or activation wakes the active tab in place.
- Settings (`alice:settings`): protection switches (ads, HTTPS upgrade, tracking strip, referrer, cosmetic hiding, erase session — off by default), stats, zoom, history/cache clear. DuckDuckGo is the only engine; the separate Search and Where sections are gone.
- WebView2 hardened with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, ad topics and SmartScreen reputation off; permissions denied.
- Bookmarks bar appears only when there is at least one bookmark. `alice:bookmarks` lists all with Edit/Delete; right-click a chip for Open, Copy, Edit, Delete.

## Downloads

Latest release: https://github.com/fuvji/alice/releases/latest

- **Windows x64:** `Alice-Setup.exe` (per-user, shortcuts, uninstaller), `Alice-Portable.exe`, `Alice-Portable.zip`, `alice-cli.exe`.
- **macOS 11+:** `Alice-macOS-arm64.zip` (Apple Silicon), `Alice-macOS-x64.zip` (Intel). Unzip and run `./alice`.
- **Linux x86_64 (glibc):** `Alice-Linux-x86_64.tar.gz`. Extract and run `./alice`. Also works on SteamOS Desktop Mode.
- `SHA256SUMS.txt` covers every file. Windows downloads are not code-signed yet.

macOS/Linux archives ship the CLI + launcher. It opens an installed Chromium-family browser (Helium, Chrome, Chromium, Brave, Edge, Vivaldi) in `--app` mode with a new disposable profile, or falls back to `open` / `xdg-open`. The native Win32 window is Windows-only.

WebView2 Runtime is required on Windows (included with Windows 10/11). The profile lives at `%LOCALAPPDATA%\Alice\WebView2` and persists between launches. Turn on **Erase session data** (off by default) to wipe it before each normal launch. Bookmarks, history and settings live beside it.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test        # 105 tests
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
| Session create | 30.4 ns | 32.9 M/s |
| Filter decision — blocked host | 58.9 ns | 17.0 M/s |
| Filter decision — clean host | 43.6 ns | 22.9 M/s |
| Filter decision — deep listed host | 62.6 ns | 16.0 M/s |
| URL parse | 468 ns | 2.14 M/s |
| Intercept — rewritten navigation | 436 ns | 2.29 M/s |
| Intercept — clean subresource | 117 ns | 8.53 M/s |
| Header plan — cross-site | 1.6 ns | 630 M/s |
| Cache hit — 2 KiB entry | 84.8 ns | 11.8 M/s |
| Omnibox resolve — search | 411 ns | 2.43 M/s |
| Omnibox resolve — bang | 231 ns | 4.33 M/s |
| Cosmetic stylesheet — site page | 419 ns | 2.39 M/s |
| Bundled filter parse (102,316 hosts) | ~0.1 s | once per process; on a worker during startup in 1.1.4 |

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

Windows · x86_64 · WebView2 159.0.4402.72 · `scripts/profile-tabs.ps1 -Counts "1,5,15"`, mixed site per tab (`127.0.0.x`), fresh profile per run, `ALICE_NO_REST=1`, awake idle after hidden tabs settle. Baseline is the installed 1.1.4 build; 1.1.5 is the release build. Memory sums Alice and its WebView2 process tree; CPU is process CPU over a 3 s sample.

| Open tabs | Build / phase | Processes | Working set | Private working set | Commit | CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 1.1.4 settled | 7 | 287.0 MB | 74.6 MB | 133.1 MB | 0 ms/s |
| 1 | 1.1.5 settled | 7 | 287.2 MB | 75.1 MB | 131.6 MB | 0 ms/s |
| 5 | 1.1.4 settled | 11 | 427.9 MB | 161.7 MB | 296.8 MB | 0 ms/s |
| 5 | 1.1.5 live | 11 | 340.3 MB | 111.3 MB | 264.9 MB | 5.2 ms/s |
| 5 | 1.1.5 released (4 tabs) | 7 | 334.7 MB | 105.2 MB | 183.2 MB | 0 ms/s |
| 15 | 1.1.4 settled | 21 | 555.5 MB | 215.8 MB | 505.3 MB | 0 ms/s |
| 15 | 1.1.5 live | 21 | 532.1 MB | 205.1 MB | 502.9 MB | 5.2 ms/s |
| 15 | 1.1.5 released (14 tabs) | 7 | 374.9 MB | 137.4 MB | 225.1 MB | 0 ms/s |

On 1.1.4 with 15 tabs, renderers were 15 processes at 287.8 MB commit (about 19 MB each), the GPU process 116.8 MB, the browser process 56.8 MB and Alice's own app process about 19 MB. After the release phase, 1.1.5 runs one renderer (20.9 MB commit), GPU 108.3 MB, browser 52.4 MB, app 19.3 MB, two utility processes 20.7 MB and crashpad 3.5 MB. Full role-by-role output is printed by the script. The `live` CPU sample is 5.2 ms/s while the newly opened fixture pages finish settling; settled and released CPU is 0 ms/s.

## Tests

`cargo test --workspace --release` — 105 automated tests: 65 core unit, 10 engine integration, 26 native app (Windows), 3 shell, 1 documentation. `alice --self-check` adds 16 in-binary checks against the shipped filter set. Six PowerShell proof scripts drive the live WebView2 app: headers, traffic blocking, find-in-page, tab suspend/resume, cosmetic hiding, and full rest → trim → restore → stay awake (`test-rest-wake.ps1`).

## Layout

```
crates/alice-core/   engine + blocklist asset + alice-bench
crates/alice-app/    Win32 app, WebView2 host, pages, icons, update.rs
crates/alice-shell/  alice CLI, audit, macOS/Linux/SteamOS launcher
scripts/             build, package, install, package-unix.sh, proof tests, filter update
site/                single-file dark site with sliders and OS downloads
.github/workflows/   CI, weekly filter refresh, tagged multi-OS release
docs/                ARCHITECTURE.md · PRIVACY.md · BUILDING.md
```

## Honest limits

- WebView2 does the rendering and owns the cookie jar; Alice is the policy layer and chrome around it.
- Ad blocking matches 102,316 host rules plus plain CSS cosmetic rules (no scriptlets, path rules, procedural selectors or CNAME uncloaking). EasyList/Privacy lists are refreshed by `scripts/update-filters.sh`.
- macOS/Linux/SteamOS have no native window host yet: the launcher reuses an installed Chromium-family browser in app mode.
- Auto-update applies to the installed Windows build only. macOS/Linux users update the archive manually.
- No account, sync, password manager, download manager, vertical tabs, split view, tab groups or extension support. Not a Tor replacement; no anonymity network or TLS interception.
- Windows builds are unsigned; SmartScreen can warn on first launch.

Licence: proprietary, see [LICENSE](LICENSE). Privacy notes: [docs/PRIVACY.md](docs/PRIVACY.md).
