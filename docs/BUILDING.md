# Building

## Requirements

- Rust stable (tested 1.100.1 and 1.101.0) with `cargo`.
- Windows: Win32 + WebView2 Runtime (Windows 10/11) for `alice-app`; Inno Setup 6 (`ISCC.exe`) only for `Alice-Setup.exe`.
- macOS/Linux: builds `alice-core` and `alice` (CLI + native window); `alice-app` compiles as a stub.

On x86_64 Windows the build scripts of `alice-app` and `alice-shell` call the build-only crate `alice-icon-resource` to link `runtime/alice.ico` into `Alice.exe` and `alice.exe` (shipped as `alice-cli.exe`) as a real `RT_ICON` + `RT_GROUP_ICON` resource (a small COFF object written by the crate; no `windres` or `rc.exe` is needed). Other targets skip it. After a release build, `"$FREEBUFF_BUN" scripts/test-icon-resource.mjs` (or `node`) checks the embedded frames against `runtime/alice.ico`; `scripts/verify.sh` runs the same harness.

## Commands

```bash
./scripts/build.sh test        # cargo test --workspace --release
./scripts/build.sh release     # release binaries in target/release
./target/release/alice --self-check
```

Windows packaging and install:

```powershell
./scripts/package.ps1          # dist/: setup, portable exe/zip, CLI, SHA256SUMS.txt
./scripts/package.ps1 -SkipBuild
./scripts/install.ps1          # per-user App, Start Menu + Desktop shortcuts, App Paths
```

Optional Authenticode signing: `scripts/package.ps1` calls `scripts/sign.ps1` for `Alice.exe`, `alice-cli.exe` and `Alice-Setup.exe` before it writes `SHA256SUMS.txt`. Set `ALICE_SIGN_PFX_BASE64` + `ALICE_SIGN_PFX_PASSWORD` (CA-issued PFX), `ALICE_SIGN_PFX` + `ALICE_SIGN_PFX_PASSWORD`, or `ALICE_SIGN_SHA1` to enable it; without any of them the step prints `signing skipped` and the build stays unsigned. The release workflow already passes `ALICE_SIGN_PFX_BASE64`, `ALICE_SIGN_PFX_PASSWORD` and `ALICE_SIGN_SHA1` from repository secrets. See [CODE_SIGNING.md](CODE_SIGNING.md).

Unix archives (used by CI, works locally on macOS/Linux):

```bash
cargo build --release --workspace
bash scripts/package-unix.sh linux x86_64 target/release/alice dist
bash scripts/package-unix.sh macos arm64 target/release/alice dist
```

## Live checks (Windows)

```powershell
./scripts/test-find.ps1
./scripts/test-traffic.ps1
./scripts/test-headers.ps1
./scripts/test-idle.ps1
./scripts/test-rest-wake.ps1  # full rest + EcoQoS -> trim -> restore -> stay awake
./scripts/test-media-hold.ps1 # media-safe idle: audio + capture hold, then rest
./scripts/test-media-background.ps1 # muted video and WebRTC peer hold, then rest
./scripts/test-bookmark-drag.ps1 # hold-and-drag bookmark reorder, Escape cancel, click open
./scripts/test-cosmetic.ps1
./scripts/bench.ps1
./scripts/measure.ps1         # cold start, memory, CPU foreground + resting
./scripts/profile-tabs.ps1    # 1, 5 and 15 tabs: memory, CPU and per-role split
./scripts/compare-start.ps1 -BaselineExe <old.exe> -Pairs 10  # alternating A/B startup + stage medians
```

Each test launches the release app in an isolated `ALICE_DATA_DIR` with `ALICE_TRACE=1`. `test-media-hold.ps1` sets `ALICE_FAKE_MEDIA=1` so Alice adds Chromium's `--use-fake-device-for-media-stream` switch and lets the synthetic fixture start capture without a real click (the `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` environment variable is overridden by the app's own engine options); it proves a minimized tone and microphone track hold the session awake and that rest starts after capture stops, and also checks `prefers-color-scheme: dark`, autoplay and the microphone permission log. `test-media-background.ps1` proves the same for a muted playing `<video>` element in the active tab and a loopback WebRTC peer connection with a live audio track (no microphone or media element feeding the audio flag), with rest after each source stops; a third case checks that a looping muted video reports `media=0` and does not stop rest. `test-bookmark-drag.ps1` posts mouse down/move/up messages to the main window to drag bookmark chips past the end twice, checks `bookmarks.tsv` order and the move log, cancels a drag with Escape, and clicks a chip to check it still opens. It also brings Alice to the foreground, presses Ctrl+L to focus the address bar, checks a bookmark press moves keyboard focus to the main window, and cancels that drag with a real Escape key press. `test-rest-wake.ps1` needs an interactive Windows desktop: it minimizes Alice until the trace shows `session resting`, `tab 1 sleeping` and `rest trim`, checks that page ticks stop, restores and keeps the foreground, then asserts `tab 1 resumed`, `session awake`, counter continuation, a continuous 2.5 s awake hold and a second trim; it also checks rest EcoQoS flags 5 for Alice and every WebView2 child process (`TreeFlags`), rest CPU under 100 ms over a quiet second, and flags 1 on both after wake. Its FocusKeeper helper only reacquires the foreground window when another desktop window takes it. Do not click or type in the Alice window while it runs; an external Reload or F5 resets the page counter and fails the check. `scripts/verify.sh` runs this proof when Windows PowerShell is available. CI limitation: `.github/workflows/ci.yml` and `release.yml` run only `cargo test --workspace`; `test-rest-wake.ps1` needs an interactive Windows desktop, which GitHub-hosted runners do not have, so the live proof runs locally through `scripts/verify.sh`. `measure.ps1` uses fresh temporary profiles and `ALICE_NO_REST=1` for the foreground phase so desktop focus changes cannot sleep the app mid-sample; it reads the trace log with shared access so polling cannot drop `tab 1 ready`. Pass `-Runs`, `-SampleSeconds`, `-RestSeconds`, `-Exe` or `-Json` as needed. `compare-start.ps1` runs a baseline and current build in alternating pairs (A/B, then B/A) with fresh profiles and reports window, New Tab ready and, when the builds log `boot` marks (`ALICE_TRACE=1`, 1.1.4 and later), stage medians. Pass `-BaselineExe`, `-Exe`, `-Pairs`, `-StartTimeoutMs` or `-Json`. `profile-tabs.ps1` opens real tabs through the UI (Ctrl+T then a typed address) against a loopback fixture in a fresh profile with `ALICE_NO_REST=1`. `-Counts` is a comma-separated string such as `"1,5,15"`; `-SiteMode mixed` (default) uses `127.0.0.x` per tab and `-SiteMode same` uses one site; `-Exe` profiles another build; `-Json` prints results. It reports `live` (all tabs loaded), `settled` (hidden tabs asleep after 8 s), and `released` (hidden tabs asleep for 30 s released their view and renderer), each with process count, working set, private working set, commit, CPU ms/s and per-role totals (app, browser, renderer, GPU, utility, other). Use `-ReleaseTimeoutMs 0` to skip the release wait for a pre-1.1.5 build.

## Filters

```bash
./scripts/update-filters.sh    # uBlock Origin + EasyPrivacy + EasyList → blocklist.txt
```

Then rebuild; the filter set is compiled into the binaries.

## Release workflow

`.github/workflows/release.yml` runs on `v*` tags (manual dispatch builds without publishing):

1. **windows** — tests, builds, self-check, packages, checks files, smoke-tests silent install/uninstall, uploads `dist-windows`.
2. **linux** — tests, builds, self-check, creates `Alice-Linux-x86_64.tar.gz`, uploads `dist-linux`.
3. **macos** — runs on `macos-15-intel` (hosted macOS 26 arm64 runners often wait past the 15-minute queue limit; this image still cross-builds both targets), tests, builds `aarch64-apple-darwin` and `x86_64-apple-darwin`, creates `Alice-macOS-arm64.zip` and `Alice-macOS-x64.zip`, uploads `dist-macos`.
4. **publish** — merges artifacts, writes LF-only sorted `SHA256SUMS.txt`, verifies it, checks all files exist, uploads `alice-release-all`, creates or clobbers the GitHub release.

Bump the workspace version in `Cargo.toml`, update `CHANGELOG.md`, commit, tag `vX.Y.Z`, push the tag. The installed app's auto-update compares its own version to the latest release tag, so the new tag must be higher.

## Private source backup

`fuvji/alice-source` (private) holds a complete backup of `fuvji/alice` as a git bundle. `.github/workflows/backup.yml` runs every six hours and on manual dispatch (`gh workflow run backup.yml -R fuvji/alice-source`): it runs `git clone --mirror https://github.com/fuvji/alice.git`, creates and verifies `alice.bundle` (`git bundle create --all`), writes `HOW-TO-RESTORE.md`, then force-pushes both files to branch `backup` with the workflow's own `GITHUB_TOKEN` (`permissions: contents: write`). Direct branch mirroring fails with that token: GitHub rejects pushes that create or change `.github/workflows/*` without the `workflows` permission, and the bundle keeps every branch, tag and commit unchanged instead. The backup repository's `main` holds only the workflow and README. `fuvji/alice` stays public because the Pages site, releases and auto-update read it without a token, and GitHub Pages for a private repository needs a paid plan. To restore: `git clone -b backup https://github.com/fuvji/alice-source.git backup-copy && git clone backup-copy/alice.bundle alice`; the clone has all branches, tags and history (set the `origin` remote back to `fuvji/alice` if needed).

## Website previews

The site in `site/` is a static page with one inline script (slideshow, link cleaner, idle simulator) and local preview images plus the developer picture `site/team/epufk.jpg`. The seven screenshots in `site/previews/` and the social card `site/preview.png` are generated from the real app on an interactive Windows desktop. Both scripts start the release app with `--menu-check`, which skips the single-instance guard, registry, auto-update and profile purge, in temp data and download folders; a running Alice window stays open and untouched. The inline style and script in `site/index.html` are kept compact (one line each) to stay under the 60,000-byte page cap; edit them in place and run `bash scripts/check-site.sh`.

```powershell
cargo build --release -p alice-app
./scripts/capture-previews.ps1   # site/previews/*.png, 1280 x 800, from the release app
./scripts/make-preview.ps1       # site/preview.png, the 1200 x 630 social card
```

`capture-previews.ps1` starts Alice with isolated temp data and download folders, seeds three bookmarks, serves a local "Field Notes" fixture through `scripts/lib/http-server.ps1` on port 80 as `http://localhost/journal` when port 80 is free (the helper listens dual-stack so IPv4 and IPv6 loopback both answer; otherwise it uses an ephemeral port), and captures the New Tab, Settings, Bookmarks, the fixture with the rounded right-click link menu open, a second local "Aurora Study" fixture (`/photo`, a plain `<img>` of `/art/aurora.svg`) with the four-row image context menu open, the downloads panel after three files save, and the main menu. It moves the real pointer and uses real clicks for the menu button, download button and link menu; address changes post Enter to the edit directly so a mid-capture foreground change cannot break navigation. Do not use the desktop while it runs (about 40 seconds). `make-preview.ps1` composes `site/preview.png` with GDI+ from `site/previews/browsing.png`: the headline, three stat chips, a **Download Alice** pill with a down arrow, `fuvji.github.io/alice`, `Free · Windows, macOS and Linux`, the screenshot in a rounded card and a developer row with the round `site/team/epufk.jpg` picture and `Built by @epufk · one quiet browser`; it needs the Segoe UI Variable fonts in Windows 11. `bash scripts/check-site.sh` checks the site assets (also run inside `scripts/verify.sh`), and `.github/workflows/pages.yml` publishes `site/` to `gh-pages` when the site changes.

## Notes

- `cargo check --target x86_64-unknown-linux-gnu` and `--target x86_64-apple-darwin` pass locally after `rustup target add`.
- `alice` on macOS/Linux opens its own native window: `gui/gtk.rs` loads GTK 3 and WebKitGTK 4.1/4.0 with `dlopen` (install `libwebkit2gtk-4.1-0` on Debian/Ubuntu or `webkit2gtk4.1` on Fedora); `gui/mac.rs` uses AppKit and WKWebView through the system Objective-C runtime. The window opens maximized. Host blocking uses WebKit content blockers built from the bundled host list (WebKitGTK 2.24+ API on Linux; `WKContentRuleListStore` on macOS); stored lists are loaded by content hash, and WebKit compiles them in the background on the first launch after install or a list update. Downloads are captured through `WebKitWebContext::download-started` on Linux and `WKDownload` on macOS 11.3+. `cargo check -p alice --target …` compiles both backends from Windows; neither runtime was exercised on Windows.
- `scripts/package-unix.sh linux x86_64 target/release/alice dist` stages `alice`, `alice.desktop`, `alice.svg`, `install.sh`, README and licence. `scripts/package-unix.sh macos arm64 <binary> dist` stages `Alice.app` with `Contents/MacOS/alice`, `Info.plist` and `PkgInfo`.
- Proofs: `scripts/test-image-save.ps1` 8/8 (launches the release app with `--menu-check`, right-clicks a local image with the real pointer, presses **Save image** in the `AliceContextWindow` popup (four image rows, 233 px tall at 96 DPI) and checks the file bytes in the download folder, the Downloads list row, the download icon state, the closed menu, a `data:` URL image saved as `image.png`, a failed save logged and listed as Interrupted with no file, and a CSS background image whose **Set as desktop wallpaper** row decodes to a 24-bit `wallpaper.bmp` in the isolated data folder — the check window never changes the real desktop) and `scripts/test-downloads.ps1` 20/20 (attachment saved through the WebView2 download event, download icon active then unseen, toolbar button opens the downloads panel window on the first click and not a tab, an outside click and Escape close the panel, clicking a finished row in the panel opens/checks the file and hides the icon, a second and third download bring the icon back, Show all opens the Downloads page, real Tab/Enter page link clicks open a file, clear the list and open the folder through the web-message bridge, the panel Open folder and Clear list footer buttons work and close the panel, and a form POST with `target="_blank"` is adopted into a new Alice tab, follows a 302 and a script redirect, and saves the attachment) and `scripts/test-chat-idle.ps1` 12/12 (a real loopback WebSocket holds moderate idle, no rest/sleep/release, wake without reload, Alice and every WebView2 child process report EcoQoS flags 1 with `energy efficiency · moderate` and `energy tree` during the chat hold, and flags 1 with `energy efficiency` and `energy tree` after returning). Both proofs read power state through the shared `scripts/lib/power-tree.ps1` helper (`PowerTree::Flags`, `TreeFlags`, `CpuMs`). `scripts/test-rest-wake.ps1` 15/15 also reads the power-throttling state back through `ntdll!NtQueryInformationProcess(77)`: flags 5 (`EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION`) with `energy efficiency · rest` on Alice and every WebView2 child process at rest, under 100 ms of CPU over a quiet second, and flags 1 (`EXECUTION_SPEED`) with `energy efficiency` on Alice and the children after wake. Efficiency mode is on from launch (`init_energy`), awake, in moderate idle and at rest.
- Auto-update runs only for installed Windows builds (`%LOCALAPPDATA%\Alice\App\Alice.exe`). Set `ALICE_NO_UPDATE=1` to disable; `alice-app.exe --update-check` writes `update-check.txt` and exits. There is no manual update button.
- Update logs live in `%LOCALAPPDATA%\Alice\update`: `update.log` for check/download/trigger steps and `install.log` for the hidden install helper (helper start, setup exit code, failure, relaunch result).
