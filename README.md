# Alice

**The quiet browser.** A Rust policy engine plus a native Windows window that upgrades, strips and filters every request before it leaves the machine.

`alice-core 1.1.0` · codename **Aurora** · Windows native app · macOS/Linux/SteamOS launcher + CLI · [live site](https://alice-nb1tvs.freebuff.site)

## Pieces

| Crate | Role |
| --- | --- |
| `alice-core` | Zero-dependency engine: URL parse, DuckDuckGo-only omnibox, tracking strip, 102,316-host filter, header plan, storage partition, bounded cache. |
| `alice-app` | Native Windows app: Win32 frame, tabs, toolbar, address bar, bookmarks, settings, raw WebView2 host, auto-updater. Windows-only. |
| `alice-shell` | `alice` CLI/launcher: audit, self-check, stats; opens a Chromium-family app window with a disposable profile on macOS/Linux (system browser fallback). |

## What changed in 1.1.0

- **DuckDuckGo only** — other engines and their bangs are gone.
- **Stronger blocking** — 102,316 host rules from uBlock Origin + EasyList + EasyPrivacy, 12 generic and 1,879 site cosmetic rules.
- **Fast full rest** — minimized or unfocused puts every tab into full rest on the next governor tick (≤0.25 s, no grace period). Hidden tabs get low memory at once and sleep after 8 s foreground; the visible foreground tab never blanks while you read. Input wakes in place.
- **Cleaner chrome** — brighter toolbar icons, clearer field outline, no empty bookmark row, new tab search bar focused on launch and `Ctrl+T`.
- **Auto-update (installed Windows)** — checks GitHub releases at startup and every 6 h, downloads and SHA-256 verifies `Alice-Setup.exe`, installs after 10 s rest or on exit, then restarts. `ALICE_NO_UPDATE=1` turns it off.
- **macOS and Linux downloads** — `Alice-macOS-arm64.zip`, `Alice-macOS-x64.zip`, `Alice-Linux-x86_64.tar.gz` built and published by CI with the Windows files.

## Browser

- Win32 + WebView2 native window on Windows 10/11 x64. No Helium/Chrome/Edge window is launched.
- Dark only. Thin GDI+ icons, rounded address pill with accent focus ring, rounded tabs, native dark menus and bookmark editor.
- Tabs: **+**, `Ctrl+T` new; **×**, `Ctrl+W`, middle-click close; `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle; `Ctrl+Shift+T` reopen. `Ctrl+L`/`Ctrl+K` address bar, `Ctrl+F` find, `Ctrl+D` bookmark, `Ctrl+H` history.
- Every tab is its own WebView2 controller. Hidden tabs get the low memory target and sleep after 8 s; minimised or unfocused puts every controller into full rest on the next tick (≤0.25 s). While resting, only a 4 Hz foreground check runs; no page scripts or wake timer.
- Settings (`alice:settings`): protection switches (ads, HTTPS upgrade, tracking strip, referrer, cosmetic hiding, erase session), zoom, history/cache clear. Search engine row is DuckDuckGo only.
- WebView2 hardened with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, ad topics and SmartScreen reputation off; permissions denied.
- Bookmarks bar appears only when there is at least one bookmark. `alice:bookmarks` lists all with Edit/Delete; right-click a chip for Open, Copy, Edit, Delete.

## Downloads

Latest release: https://github.com/fuvji/alice/releases/latest

- **Windows x64:** `Alice-Setup.exe` (per-user, shortcuts, uninstaller), `Alice-Portable.exe`, `Alice-Portable.zip`, `alice-cli.exe`.
- **macOS 11+:** `Alice-macOS-arm64.zip` (Apple Silicon), `Alice-macOS-x64.zip` (Intel). Unzip and run `./alice`.
- **Linux x86_64 (glibc):** `Alice-Linux-x86_64.tar.gz`. Extract and run `./alice`. Also works on SteamOS Desktop Mode.
- `SHA256SUMS.txt` covers every file. Windows downloads are not code-signed yet.

macOS/Linux archives ship the CLI + launcher. It opens an installed Chromium-family browser (Helium, Chrome, Chromium, Brave, Edge, Vivaldi) in `--app` mode with a new disposable profile, or falls back to `open` / `xdg-open`. The native Win32 window is Windows-only.

WebView2 Runtime is required on Windows (included with Windows 10/11). The profile lives at `%LOCALAPPDATA%\Alice\WebView2` and is erased before each launch while **Erase session data** is on. Bookmarks, history and settings live beside it.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test        # 92 tests
./scripts/build.sh release
./target/release/alice --self-check
./scripts/package.ps1          # Windows dist/ (Inno Setup 6 for setup exe)
./scripts/install.ps1          # per-user install + shortcuts
```

Live checks: `scripts/test-find.ps1`, `test-traffic.ps1`, `test-headers.ps1`, `test-idle.ps1`, `test-cosmetic.ps1`.
`cargo run --release -p alice-core --bin alice-bench` measures the engine. `ALICE_TRACE=1` writes an opt-in log to the data directory.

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
| Bundled filter parse (102,316 hosts) | ~0.1 s | once per process |

Numbers move a few percent between runs. Reproduce on your machine.

## Tests

`cargo test --workspace --release` — 92 automated tests: 64 core unit, 10 engine integration, 14 native app (Windows), 3 shell, 1 documentation. `alice --self-check` adds 16 in-binary checks against the shipped filter set. Five PowerShell proof scripts drive the live WebView2 app: headers, traffic blocking, find-in-page, tab suspend/resume and cosmetic hiding.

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
