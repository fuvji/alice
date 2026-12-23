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

Every request is: (1) upgraded to HTTPS, (2) stripped of 86 tracking parameters (including `fbclid`, `gclid`, `utm_*`, `msclkid`, `mtm_*`, `pk_*` and `si`/`spm` share IDs), (3) matched against 102,725 ad/tracker/telemetry hosts, (4) header-shaped. Documents pass ad rules so deliberate navigation lands; telemetry is blocked at all types. On YouTube, while **Block ads** is on, Alice Browser also refuses first-party ad endpoints and runs a local script before page scripts that removes ad breaks from player responses and inline data; the script adds no network requests and no identifiers. On Windows, WebView2 runs with background networking, component updates, crash upload, pings, field trials, sync, Privacy Sandbox, ad topics, attribution, Edge identity/shopping/on-ramp and SmartScreen checks disabled, plus WebRTC public-interface-only, `en-US`, automatic media playback and a forced dark preferred color scheme for pages. Full switch list: [ARCHITECTURE.md](ARCHITECTURE.md).

## Idle and media

When a tab is audible or holds a microphone, camera or screen-capture track, the idle governor never suspends it, never lowers its memory target and never releases its view while Alice Browser is minimized or in the background; quiet tabs still rest. A capture probe runs once on background transition, on tab activation and every 1.5 s only while media is active, and stops when media stops. The probe reads the page's own capture-track counter and adds no network request or identifier.

## Network calls Alice itself makes

- **Auto-update (installed Windows build):** HTTPS GET to `api.github.com/repos/fuvji/alice/releases/latest` 3 s after startup and every 6 h; if newer, downloads `Alice-Setup.exe` and `SHA256SUMS.txt` from GitHub (HTTPS redirects only; HTTPS→HTTP downgrades are refused). A verified update installs after 4 s of rest or on exit. No account, cookie or identifier is added. Disable with `ALICE_NO_UPDATE=1`; portable and test runs skip it.
- **Bookmark favicons:** HTTPS GET to `https://<bookmark host>/favicon.ico` once per bookmark host when no valid cached icon exists, in a worker thread. No cookies, referrer or identifier are sent; only a file with the ICO header is kept. Remove the bookmark and delete `%LOCALAPPDATA%\Alice\icons` to clear the cache.
- **Search:** only when you submit a query, via DuckDuckGo.
- **Web pages:** whatever the page requests, after the policy above.
- **Filter updates:** manual `scripts/update-filters.sh` only; plain GETs of public lists.

## Data at rest

- Bookmark favicons: `%LOCALAPPDATA%\Alice\icons\<hash>.ico` (or `ALICE_DATA_DIR\icons`). Alice downloads `https://<bookmark host>/favicon.ico` directly with WinHTTP only for a host that has a bookmark, keeps valid ICO files only, and sends no cookies or identifiers. Local files stay on disk until Alice's data folder is removed.

- WebView2 profile: `%LOCALAPPDATA%\Alice\WebView2`; stays between launches so sign-ins persist. **Erase session data** (off by default) deletes the profile before each normal launch; a check run never erases its profile. On macOS/Linux the launcher creates a fresh temp profile per launch.
- Bookmarks, history, settings: `bookmarks.tsv`, `history.tsv`, `settings.conf` in `%LOCALAPPDATA%\Alice` (or `ALICE_DATA_DIR`); local only. Clear history from Settings. `settings.conf` stores `settings_version=2`; a legacy file without that version (1.1.1 or older) resets **Erase session data** to off once. Turning the switch on in 1.1.2 saves version 2 and is honored on later launches.
- Engine cache: in memory, bounded, overwritten before release.
- Update files: `<data>/update/Alice-Setup.exe`, `ready.txt`, `install-update.ps1`, `update.log` and `install.log`; local only. The logs hold timestamps, version tag, setup size/SHA-256 and setup exit code. The downloaded setup is removed after a successful install and kept for diagnosis if installation fails.
- Uninstall: the Inno Setup uninstaller is in `%LOCALAPPDATA%\Alice\App\unins000.exe` and is reachable from the Start Menu **Uninstall Alice Browser** shortcut or Settings → Uninstall (installed builds only). `[UninstallDelete]` removes the WebView2 profile, update downloads/logs, favicon cache, `settings.conf`, `bookmarks.tsv`, `history.tsv`, `app.log` and old Alice shortcuts. The portable exe has no uninstaller; deleting it leaves no registry entry or files outside its chosen data folder.

## Limits

Alice Browser is not Tor. It does not hide your public IP address from sites or WebRTC peers; hiding it needs a VPN or proxy, and Alice Browser does not bundle one. It does not spoof canvas/WebGL/fonts/timezone and relies on WebView2's process isolation. The YouTube filter removes client-delivered ad breaks from player JSON; server-stitched ads (SSAI) and changed response shapes are not covered. Windows builds are not code-signed yet; the signing options and the repository hook are in [CODE_SIGNING.md](CODE_SIGNING.md).
