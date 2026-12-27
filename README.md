# Alice

**The quiet browser.** A Rust policy engine plus a native window on Windows, macOS and Linux that upgrades, strips and filters requests before they leave the machine — with smart idle for Discord and chat apps, built-in downloads, no history and a small dark UI. Alice opens maximized, filling the screen.

`alice-core 1.2.0` · codename **Aurora** · Windows · macOS · Linux · [live site](https://fuvji.github.io/alice/)

## Previews

Six real screenshots of Alice, captured by `scripts/capture-previews.ps1` and shown in the slideshow on the site (`site/index.html`).

| **New Tab**<br>![Alice New Tab](site/previews/newtab.png) | **Right-click menu**<br>![Rounded link context menu](site/previews/browsing.png) | **Downloads panel**<br>![Downloads panel under the toolbar](site/previews/downloads.png) |
| --- | --- | --- |
| **Menu and remembered zoom**<br>![Main menu with the zoom stepper](site/previews/menu.png) | **Settings**<br>![Settings page with protection switches](site/previews/settings.png) | **Bookmarks**<br>![Bookmarks page with Edit and Delete](site/previews/bookmarks.png) |

The previews are 1280 x 800 PNG files in `site/previews/`. `scripts/make-preview.ps1` builds the 1200 x 630 social card `site/preview.png` (195,454 bytes, the link preview for the site) from `site/previews/browsing.png`. Run both scripts on an interactive Windows desktop; they start an isolated app with `--menu-check` in temp folders, so your own Alice window can stay open. `scripts/check-site.sh` (also part of `scripts/verify.sh`) checks the site assets, and `.github/workflows/pages.yml` publishes `site/` to `gh-pages` when the site changes.

## Pieces

| Crate | Role |
| --- | --- |
| `alice-core` | Zero-dependency engine: URL parse, DuckDuckGo-only omnibox, local `!bangs`, tracking strip (86 parameters), compiled 102,725-host filter, cosmetic rules, header plan, storage partition, bounded cache. |
| `alice-app` | Native Windows app: Win32 frame, tabs, bookmarks, settings, downloads, raw WebView2 host, smart idle governor, auto-updater, uninstaller. |
| `alice-shell` | `alice` CLI (`--audit`, `--self-check`, `--stats`, `--version`) and the Linux/macOS window. Shared tab/bookmark/settings brain in `gui_core.rs`; `gui/gtk.rs` uses GTK 3 + WebKitGTK loaded at run time, `gui/mac.rs` uses AppKit + WKWebView through the system Objective-C runtime. No extra crates. |

## Browser

- **Chrome:** one 36 px bar with Back, Forward, Reload, the address field with the Star inside, inline pill tabs, `+`, an optional download button and the menu. The download button sits directly left of the menu, appears only after a download starts in this session, and goes away when you open the file, clear the list or restart Alice. Clicking it opens a small Chromium-style downloads panel under the button instead of a tab: the newest saves come first with their status, a **Show all** link opens the Downloads page, and **Open folder** and **Clear list** sit in the footer. Clicking a finished file opens and checks it; clicking outside the panel, pressing Esc or right-clicking closes it. While a download is active the button is drawn in Alice's accent color with a soft accent wash and the panel row shows a progress bar; a finished, unchecked download shows the button in the neutral icon color. The window opens maximized (fills the screen) on Windows, Linux and macOS, never minimized. The `− value% +` zoom pill appears only while zoom changes and hides after 1.6 s. Rounded corners everywhere; thin weight-100 type. Right-click on a page, a link, an image, an input field, the address bar or a bookmark chip opens Alice's own rounded menu with thin type, line icons and shortcuts (Open link in new tab, Save image, Copy link address, Copy image address, Cut, Copy, Paste, Select all, Back, Forward, Reload); **Save image** appears when you right-click a picture and saves it straight to your Downloads folder, which lights the download button. The default engine menu is off.
- **Tabs:** `Ctrl+T` new, `Ctrl+W` close, middle-click close, `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle, `Ctrl+Shift+T` reopen, `Ctrl+L` / `Ctrl+K` address bar, `Ctrl+F` find, `Ctrl+D` bookmark, `Ctrl+J` downloads, `Ctrl+Shift+O` bookmarks page, `Ctrl+Shift+B` bookmarks bar, `Ctrl+` `+`/`-`/`0` zoom (90% default, 50–300%). A zoom level set with the toolbar zoom pill or the menu Zoom stepper becomes the start zoom of every new tab and survives a restart; keyboard and Ctrl+wheel zoom stay on the current tab and are not remembered. No `Ctrl+H`: history is gone. `F5`, `Ctrl+1`–`Ctrl+9`, `Ctrl+PageUp`/`Ctrl+PageDown` and `Alt+Left`/`Alt+Right` work in the Linux and macOS window too.
- **Smart idle:** unfocused or minimized, quiet tabs rest in about 1 s after a 0.75 s media probe and working sets are trimmed. Hidden tabs sleep after 8 s and release their renderer 30 s later. Media, calls and capture hold the session awake. Chat apps with a live WebSocket (Discord, WhatsApp, Telegram, Messenger, Slack, Teams, Element, Matrix, Zulip, Rocket.Chat, Mattermost) use **moderate idle** in the background: the session stays awake at 1 Hz, the tab is never suspended or released, and returning wakes it at once with no reload. These sleep rules are in the Windows app; on Linux and macOS tabs never sleep or reload, so chat apps stay connected there too.
- **Bookmarks:** bar appears when bookmarks exist; new bookmarks are added on the **right** end. Drag chips to reorder (accent drop line, Esc cancels), click to open, right-click for **Open bookmark, Copy link, Edit bookmark…, Delete bookmark** in the rounded menu, which closes on Esc or a click outside (the inline editor changes name and address; an empty name saves an icon-only chip). Each chip shows the site icon. `bookmarks.tsv` keeps the order. The right-click actions work on Windows, Linux and macOS, and the `alice:bookmarks` page lists every bookmark with inline Edit and Delete.
- **Downloads:** files save without a dialog to your Downloads folder with a unique name on every platform (Windows captures the WebView2 download event; Linux captures the WebKitGTK download; macOS 11.3+ captures WKDownload link and response downloads; `ALICE_DOWNLOAD_DIR` overrides the folder). The Downloads page (`alice:downloads`, toolbar download button, menu row, `Ctrl+J`) lists files saved this session; a **Downloading** badge marks an active transfer and **New** marks a finished file you have not opened yet. Click a finished file's name to open it and check it (an active transfer is not a link yet); **Clear list** empties the list and **Open Downloads folder** opens the folder; an interrupted transfer gets an **Interrupted** badge. Those page actions work on Windows through a web-message bridge from Alice's internal pages; the bookmark Edit/Delete buttons and settings switches use the same bridge. The full page opens from **Show all** in the panel, the menu row, `Ctrl+J` or a typed `alice:downloads`. Before any save, Linux and macOS list the newest files already in the folder. **Save image** in the page right-click menu saves a picture (http, https or `data:` URL, up to 64 MiB; a `data:` URL up to 64 KiB) into the same folder with a new name, never replacing an existing file, and lists it like any other download. It follows Alice's request policy: a blocked host is refused, plain `http://` is upgraded, tracking parameters are stripped, and the Referer is only the page origin for same-site images (none cross-site). Only image data is saved; a failed save gets the **Interrupted** badge and a log line.
- **No history:** Alice never records visited pages; no History page or `Ctrl+H`. An old `history.tsv` is deleted at startup.
- **Settings (`alice:settings`):** block ads & trackers, hide cookie notices, upgrade links to HTTPS, strip tracking parameters, withhold cross-site referrers, erase session data (off by default so sign-ins survive), bookmarks bar, session stats, wipe cache. DuckDuckGo is the only engine, with local `!bangs` on New Tab.
- **Privacy:** every request is upgraded, stripped of 86 tracking parameters and matched against 102,725 hosts (WebView2 request filter on Windows; WebKit content blocker rule lists on Linux and macOS); client hints are stripped; cross-site referrers are withheld. WebView2 runs with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, notifications and SmartScreen checks disabled. See [docs/PRIVACY.md](docs/PRIVACY.md).
- **New windows and downloads:** a link or form that opens a new window or needs a POST (for example the OBS Studio download) is adopted into a new Alice tab, which sends the original request and saves the file without a dialog.
- **Windows window:** closing the X or the last tab exits at once; Alice registers as a default-browser candidate and opens Windows Default apps from Settings. The uninstaller removes the app, the WebView2 profile, settings, bookmarks, favicons, update files, logs, shortcuts and the Alice registry keys, so nothing stays behind. Builds are unsigned; see [docs/CODE_SIGNING.md](docs/CODE_SIGNING.md).

## Downloads

Latest release: https://github.com/fuvji/alice/releases/latest

- **Windows x64:** `Alice-Setup.exe` (per-user, shortcuts, uninstaller), `Alice-Portable.exe`, `Alice-Portable.zip`, `alice-cli.exe`.
- **macOS 11+:** `Alice-macOS-arm64.zip`, `Alice-macOS-x64.zip` — native `Alice.app` (AppKit + WKWebView). Unzip, move to Applications, open it. Automatic download capture and link-download actions need macOS 11.3 or newer. Unsigned: right-click → Open the first time.
- **Linux x86_64 (glibc) / SteamOS Desktop Mode:** `Alice-Linux-x86_64.tar.gz` — native `alice` window (GTK 3 + WebKitGTK). Run `./alice` or `./install.sh` for the app menu. Needs GTK 3 and WebKitGTK 4.1 (`libwebkit2gtk-4.1-0` on Debian/Ubuntu, `webkit2gtk4.1` on Fedora); Alice loads them at run time and names the package if one is missing.

`SHA256SUMS.txt` covers every file. Windows downloads are not code-signed yet.

All three platforms block the same 102,725 hosts. Windows checks every WebView2 request against the compact filter. Linux and macOS turn the same host list into WebKit content blocker rule lists for non-page loads (images, scripts, styles, XHR/fetch, sockets, media, popups and pings), split into four lists of up to 34,000 rules; top-level pages stay under the page policy, as on Windows. The lists are compiled in the background the first time after install or a list update and are looked up by content hash on later launches, so they load without a new compile. A page opened during that first background compile can load before the lists apply. Linux and macOS also apply the page policy (HTTPS upgrade, tracking strip, top-level refusal), cosmetic CSS hiding, the YouTube ad filter and the 26 generic cosmetic selectors. Automatic download capture uses the WebView2 download event on Windows, the WebKitGTK download handler on Linux and WKDownload on macOS 11.3+. Very old WebKitGTK versions without the content-filter or download API, and macOS 11.0–11.2, still browse with the page policy and the folder listing. Auto-update, default-browser registration, the uninstall entry and the smart idle sleep rules stay Windows-only (Linux and macOS tabs stay awake instead).

Defaults live in `%LOCALAPPDATA%\Alice` (Windows), `~/.local/share/alice` (Linux) or `~/Library/Application Support/Alice` (macOS); `ALICE_DATA_DIR` overrides all three. `settings.conf`, `bookmarks.tsv` and the engine profile live together. **Erase session data** (off by default) wipes cookies and storage before the next launch. No history file exists.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test
./scripts/build.sh release
./target/release/alice --self-check
./scripts/package.ps1          # Windows dist/ (Inno Setup 6 for setup exe)
./scripts/install.ps1          # per-user install + shortcuts
```

`scripts/verify.sh` runs the tests, release build, YouTube script harness, self-check, benchmarks and the live Windows proofs: `test-rest-wake.ps1`, `test-media-hold.ps1`, `test-media-background.ps1`, `test-frame-capture.ps1`, `test-late-capture.ps1`, `test-bookmark-edit.ps1`, `test-bookmark-drag.ps1`, `test-downloads.ps1`, `test-image-save.ps1`, `test-chat-idle.ps1`, plus cross-target `cargo check` for Linux and macOS and a packaging syntax check. Live proofs need an interactive Windows desktop. See [docs/BUILDING.md](docs/BUILDING.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Credit

Built and maintained by [@epufk](https://github.com/epufk).
