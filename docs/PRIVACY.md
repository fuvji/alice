# Privacy

Alice collects nothing. This page lists what leaves the machine.

## Never done

| Behaviour | Alice |
| --- | --- |
| Telemetry, usage pings, crash reports | no code path; never sent |
| Account, sign-in, sync, remote suggestions | does not exist |
| Remote fonts/assets in chrome | none; inline only |
| Ad/tracker/telemetry requests | refused by the engine for documents and every WebView2 subresource |
| Client hints | `Sec-CH-*` and `x-client-data` stripped from every request |
| Cross-site referrer | withheld; same-site kept; `DNT: 1` and `Sec-GPC: 1` added |
| Permissions | autoplay is allowed; microphone and camera are allowed only when the page requests them from a user click or key gesture (`IsUserInitiated`), so calls and streams work without granting capture to a page that asks silently on load; location, notifications, clipboard read, sensors and every other kind are denied at the WebView2 boundary; web notifications are also disabled in the engine switches |
| WebRTC local addresses | `--force-webrtc-ip-handling-policy=default_public_interface_only` keeps local interface addresses out of ICE candidates; WebRTC traffic still uses the public IP |
| Fingerprint spoofing | not attempted (consistent spoofing is hard and breaks sites) |

## Request policy

Every request is: (1) upgraded to HTTPS, (2) stripped of 86 tracking parameters (including `fbclid`, `gclid`, `utm_*`, `msclkid`, `mtm_*`, `pk_*` and `si`/`spm` share IDs), (3) matched against 102,725 ad/tracker/telemetry hosts, (4) header-shaped. Documents pass ad rules so deliberate navigation lands; telemetry is blocked at all types. On YouTube, while **Block ads** is on, Alice also refuses first-party ad endpoints and runs a local script before page scripts that removes ad breaks from player responses and inline data; the script adds no network requests and no identifiers. On Windows, WebView2 runs with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, ad topics, attribution, Edge identity/shopping/on-ramp and SmartScreen checks disabled, plus WebRTC public-interface-only, `en-US`, automatic media playback and a forced dark preferred color scheme for pages. Full switch list: [ARCHITECTURE.md](ARCHITECTURE.md).

## Idle and media

When a tab is audible, holds a microphone, camera or screen-capture track, or has a connected WebRTC call with a live track in any tab, the idle governor never suspends it, never lowers its memory target and never releases its view while Alice is minimized or in the background; the same applies to the active tab while it plays audio or video (including muted, non-looping video). Quiet tabs, hidden muted video tabs and looping muted decoration still rest. A media probe runs once on background transition, on tab activation and every 1.5 s only while media is active, and stops when media stops. The probe counts the page's own capture tracks, active peer connections and non-looping playing media elements and adds no network request or identifier.

## Network calls Alice itself makes

- **Auto-update (installed Windows build):** HTTPS GET to `api.github.com/repos/fuvji/alice/releases/latest` 3 s after startup and every 6 h; if newer, downloads `Alice-Setup.exe` and `SHA256SUMS.txt` from GitHub (HTTPS redirects only; HTTPS→HTTP downgrades are refused). A verified update installs after 4 s of rest or on exit. There is no manual update button. No account, cookie or identifier is added. Disable with `ALICE_NO_UPDATE=1`; portable and test runs skip it.
- **Site icons (bookmarks bar and tabs):** HTTPS-only GETs once per bookmark or open-tab host when no valid cached icon exists, in a worker thread (redirects to non-HTTPS URLs are refused): `https://<bookmark host>/favicon.ico` (and the `www.` host for a bare two-label domain); if that fails, the page at `https://<bookmark host>/` (first 256 KiB) to read its `<link rel=icon>` / manifest icon URLs and download at most ten of them; if the site declares no usable icon, one request to `https://icons.duckduckgo.com/ip3/<host>.ico`. No cookies, referrer or identifier are sent; only a valid ICO file or a PNG wrapped in an ICO container is kept. Delete `%LOCALAPPDATA%\Alice\icons` to clear the cache.
- **Search:** only when you submit a query, via DuckDuckGo.
- **Web pages:** whatever the page requests, after the policy above.
- **Filter updates:** manual `scripts/update-filters.sh` only; plain GETs of public lists.

## Data at rest

- Site icons: `%LOCALAPPDATA%\Alice\icons\<hash>.ico` (or `ALICE_DATA_DIR\icons`). Alice downloads icons directly with WinHTTP only for a host that has a bookmark or an open tab, keeps only valid ICO files (PNG icons are wrapped in an ICO container), and sends no cookies or identifiers. Local files stay on disk until Alice's data folder is removed.
- **External apps and Developer Tools:** pages cannot open external apps. WebView2's `LaunchingExternalUriScheme` event is cancelled locally for every scheme (for example `medal://…`), so no external-app prompt appears and no app starts. Developer Tools (F12) is a local WebView2 window; it sends nothing.

- WebView2 profile: `%LOCALAPPDATA%\Alice\WebView2`; stays between launches so sign-ins persist. **Erase session data** (off by default) deletes the profile before each normal launch; a check run never erases its profile. The macOS window uses the default WKWebView data store (or a non-persistent store when Erase session data is on). The Linux window keeps WebKit data in `<data>/webkit` and removes it before launch when Erase session data is on.
- Bookmarks and settings: `bookmarks.tsv` and `settings.conf` in `%LOCALAPPDATA%\Alice` (Windows), `~/.local/share/alice` (Linux) or `~/Library/Application Support/Alice` (macOS); `ALICE_DATA_DIR` overrides the folder. `settings.conf` stores `settings_version=2`; a legacy file without that version (1.1.1 or older) resets **Erase session data** to off once. Turning the switch on in 1.1.2 saves version 2 and is honored on later launches. Alice keeps **no browsing history**: there is no history file (an old `history.tsv` is deleted at startup) and no History page.
- Engine cache: in memory, bounded, overwritten before release.
- Update files: `<data>/update/Alice-Setup.exe`, `ready.txt`, `install-update.ps1`, `update.log` and `install.log`; local only. The logs hold timestamps, version tag, setup size/SHA-256 and setup exit code. The downloaded setup is removed after a successful install and kept for diagnosis if installation fails.
- Uninstall: the Inno Setup uninstaller is in `%LOCALAPPDATA%\Alice\App\unins000.exe` and is reachable from the Start Menu **Uninstall Alice** shortcut or Settings → Uninstall (installed builds only). After the files are removed, `CurUninstallStepChanged(usPostUninstall)` deletes the whole `%LOCALAPPDATA%\Alice` folder (app, WebView2 profile, favicon cache, settings, bookmarks, update files, logs) with retries for files that are still closing, and removes the Alice registry keys (`StartMenuInternet\Alice`, `AliceHTML`, `App Paths\Alice.exe` and the `RegisteredApplications` value); `[UninstallDelete]` lists the same data folders as a backup. On Linux delete `~/.local/share/alice`; on macOS delete `~/Library/Application Support/Alice` and the app's WebKit data. The portable exe has no uninstaller; deleting it leaves no registry entry or files outside its chosen data folder.
- Downloads: saved files stay in your Downloads folder (override with `ALICE_DOWNLOAD_DIR`). On all three platforms the Downloads page lists saves from the current session with Clear list and Open Downloads folder, the toolbar download button appears only while a download is active or an opened-file check is pending, and clicking it opens a small downloads panel (newest saves, Show all, Open folder, Clear list) that closes on an outside click or Esc; this state is held in memory only and clears on restart. Opening a file from the page or the panel calls the system file handler for that file. On Windows, internal pages send their `alice:` actions (downloads, bookmarks, settings) to the host as WebView2 web messages; the host accepts a message only when the sending tab is an internal page and the message is an `alice:` address, and messages from normal web pages are ignored. No action adds a network request. When the session list is empty on Linux or macOS the page lists the newest files already in your Downloads folder. Compiled content-blocker rules are cached by WebKit under the app's WebKit data folder (`<data>/webkit/filters` on Linux; the default WKContentRuleListStore on macOS); they hold filter rules only, not browsing data.

## Limits

Alice is not Tor. It does not hide your public IP address from sites or WebRTC peers; hiding it needs a VPN or proxy, and Alice does not bundle one. It does not spoof canvas/WebGL/fonts/timezone and relies on WebView2's process isolation. The YouTube filter removes client-delivered ad breaks from player JSON; server-stitched ads (SSAI) and changed response shapes are not covered. Windows builds are not code-signed yet; the signing options and the repository hook are in [CODE_SIGNING.md](CODE_SIGNING.md).
