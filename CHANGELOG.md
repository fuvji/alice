# Changelog

## Alice 1.0.0 (Aurora)

First public Windows release: a per-user setup program and portable builds.

### Downloads

- **Alice-Setup.exe** — per-user installer for Windows 10/11 x64. Installs to
  `%LOCALAPPDATA%\Alice\App`, adds Start Menu and Desktop shortcuts, registers
  `Alice` for Win+R and Windows search, and includes an uninstaller.
- **Alice-Portable.exe** — the native browser as one executable.
- **Alice-Portable.zip** — app, audit CLI, icon, licence and README.
- **alice-cli.exe** — the `alice --audit`, `--stats` and `--self-check` CLI.
- **SHA256SUMS.txt** — checksums for every release file.

Alice needs the Microsoft Edge WebView2 Runtime, which ships with Windows 10
and 11 and is available from Microsoft for older machines.

### Browser

- Native Win32 window with dark chrome, rounded tabs, an always-on bookmarks
  bar and a dark popup menu.
- **Bookmark management:** right-click any bookmark chip to open it, copy its
  link, edit its title and address, or delete it. Edits are saved immediately.
  The bookmarks page also lists every bookmark with Edit and Delete buttons,
  including chips that do not fit on the bar. The editor stays on screen when
  Alice is maximized or near a screen edge.
- **Address bar management:** right-click for Undo, Cut, Copy, Paste, Delete
  and Select all, including on an unfocused bar: it focuses, clears the hint
  and selects the address so Paste replaces it cleanly. `Ctrl+L` or `Ctrl+K`
  focuses the bar, `Ctrl+A` selects all, and Esc restores the current address.
- **Cleaner New Tab:** the two quick links are gone. The search box resolves
  URLs, bare hosts, search queries and local `!bangs` directly.
- **Search engine chips:** choose DuckDuckGo, Brave, Startpage, Google or Bing
  in Settings; New Tab and the address bar follow the choice.
- **More protection controls:** cookie-banner hiding now has its own setting,
  next to ad blocking, HTTPS upgrade, tracking removal, referrer policy and
  session erase.
- **Stronger idle rest:** hidden tabs sleep after 30 s in the foreground and
  3 s in the background. After a 3 s background grace, or about 33–35 s of user
  idle, every tab (including the active one) is hidden and suspended. The
  active tab resumes in place on native input or activation; no wake timer
  polls while resting.
- **Hardened engine switches:** extra Chromium features are disabled, including
  Privacy Sandbox APIs, ad topics, attribution reporting and background mode.
  The browser runs dark, sends a reduced Accept-Language, and keeps the
  existing client-hint, referrer and DNT/Sec-GPC shaping.

### Engine and data

- Refreshed the bundled uBlock Origin host, privacy, badware, resource-abuse
  and cookie/annoyance rules.
- Fixed favicon and tab text handling for `&` in bookmark and tab labels.
- Added live-tested bookmark edit/delete, address-bar paste and dark menus.
- Fixed unfocused address-bar paste, off-screen bookmark editor placement and
  LF-only `SHA256SUMS.txt` that passes `sha256sum -c` on every platform.
- Added release packaging, installer smoke tests, checksums and website
  download links.
