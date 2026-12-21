# Changelog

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
