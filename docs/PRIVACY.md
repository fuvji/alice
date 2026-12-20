# Privacy

This document describes what Alice does with data, and which parts of the
engine policy the native shell wires into WebView2 today. It is deliberately
short, because Alice collects nothing.

## What Alice never does

| Behaviour | Alice |
| --- | --- |
| Telemetry or usage pings | never sent |
| Crash reports | never sent |
| Account, sign-in, sync | does not exist |
| Remote search suggestions | not implemented |
| Remote font or asset loading in chrome | none; the UI ships inline |
| Ad, tracker or telemetry requests | refused by the engine for top-level documents and every WebView2 subresource |
| Third-party cookies | platform WebView2 default within a session; the profile is erased before the next launch |
| Location, camera, microphone, notifications, clipboard, sensors | every WebView2 permission request is denied; clipboard copy/paste happens only on explicit user actions in the chrome |
| Fingerprint-enriching client hints | `Sec-CH-*` and `x-client-data` stripped from every document and subresource before it leaves the app |
| Referrer to another site | withheld on every cross-site request; same-site referrers are kept |
| Background engine services | disabled by launch switches: background networking and background mode, component updates and background component extensions, crash upload, pings, field trials, sync, domain reliability, client-side phishing lookups, Privacy Sandbox APIs, ad topics, attribution reporting, Edge identity/shopping/on-ramp features; OS single sign-on refused; forced dark mode and `en-US` language preference |
| Bookmarks and history | local files only; never uploaded |
| Background update check | none in the binary |

## What leaves the machine

The `alice-core` engine applies this policy to a request:

1. The URL is upgraded to HTTPS where possible.
2. Tracking parameters are removed.
3. Ad, tracker and telemetry hosts are refused.
4. Headers are reduced: `DNT: 1`, `Sec-GPC: 1`, no referrer cross-site, no
   `Sec-CH-UA-*` client hints.

In the native app, every top-level document and every WebView2 subresource
(image, script, frame, XHR/event stream) runs steps 1–4. Clicked top-level
links are rewritten before the real request when HTTPS upgrade or tracking
removal applies; refused documents get a local policy page instead of a network
request, and refused subresources get a synthetic 403 without a connection.
Step 4 is applied to live requests through `WebResourceRequested`: `DNT: 1` and
`Sec-GPC: 1` are added, client hints are removed, and a cross-site `Referer` is
set to an empty value (Chromium drops it on the wire). `scripts/test-headers.ps1`
asserts this against a raw local socket. Step 5 remains an engine API used by
the CLI and audit; WebView2 owns its cookie jar inside the profile, which is
erased before the next launch by default.

Permissions are denied in the engine host: the `PermissionRequested` event sets
`DENY` for location, notifications, camera, microphone, clipboard reads and
sensors before Chromium can show a prompt. There is no per-site allow list in
this build.

Filter-list updates are the one optional outbound request. They are manual
(`scripts/update-filters.sh`), fetch plain text from uBlock Origin's list set,
and carry no identifier. The resulting host rules are compiled into
`alice-core`; WebView2 cannot load a browser extension.

## What the operating system still does

Alice uses the platform webview. Alice creates it with switches that turn off
background networking and background mode, component updates and background
component extensions, crash upload, pings, field trials, sync, domain
reliability, client-side phishing detection, Privacy Sandbox APIs, ad topics,
attribution reporting and Edge's identity, shopping and on-ramp features;
forces dark mode and an `en-US` language preference; refuses OS single sign-on;
and turns off web messages, script dialogs, host objects, password autofill and
SmartScreen reputation lookups in its settings. The separate **Hide cookie
notices & overlays** switch (`cosmetic_css`) can turn cosmetic CSS injection off
at any time. The OS can still update the runtime on its
own schedule, and OS-level services are outside Alice's control; Alice does
not pretend to contain the operating system.

## Fingerprinting

The engine reduces the surface it can control: client hints are removed on
every request, the referrer is withheld cross-site, `DNT` and `Sec-GPC` are
sent, storage is partitioned per top-level site in the engine, and cosmetic
filtering does not depend on remote rules. The native shell does not
spoof the user agent or canvas output, because inconsistent spoofing is itself
a fingerprint and it breaks sites. Real resistance to fingerprinting requires
Tor Browser-style uniformity across all users; Alice does not claim it.

## Data at rest

- Engine session cache: in memory, byte-bounded, overwritten before release.
- Cookies and site storage: owned by the WebView2 profile at
  `%LOCALAPPDATA%\Alice\WebView2`. With **Erase session data** on (the default),
  the entire profile is removed before the next launch, so cookies, cache,
  storage and shader caches do not survive a restart. Turn the switch off if you
  want a persistent profile; delete the folder to reset it immediately.
- Native app log: **disabled by default**. Normal launches write no log and
  erase any previous `%LOCALAPPDATA%\Alice\app.log`. Setting `ALICE_TRACE=1`
  opts into a local diagnostic trace (used by `scripts/test-traffic.ps1`) that
  records runtime selection, tab events, URLs, blocked subresources and
  rewritten links. The trace is never uploaded and is removed by the next
  normal launch.
- Bookmarks and history: plain local files (`bookmarks.tsv`, `history.tsv`) in
  `%LOCALAPPDATA%\Alice`, written only by the native app. A bookmark can be
  edited or deleted from its right-click menu in the always-on bar and the file
  is saved immediately. Every bookmark can also be edited or deleted from the
  bookmarks page (`alice:bookmarks`). History can be cleared from Settings
  (`alice:settings`); both files can be deleted at any time. There is no sync
  and no account.
- Clipboard: **Copy link** writes a bookmark URL only when you click it, and
  paste reads the clipboard only when you paste into the address bar. Web pages
  cannot request clipboard access; that permission is denied.

## Verifying these claims

Every engine claim above maps to code in `crates/alice-core`:

- `session.rs` — the request funnel.
- `privacy.rs` — parameter lists and header plan.
- `filter.rs` — what is refused and why.
- `cache.rs` — byte accounting and wipe.

The engine has no dependencies, so there is nothing else to audit. The native
app is a separate, small Win32/WebView2 shell in `crates/alice-app`; its
`WebResourceRequested` path and navigation rewrite are covered by
`scripts/test-traffic.ps1`, and the headers that reach a live socket are
covered by `scripts/test-headers.ps1`. The release workflow runs the workspace
tests and `alice --self-check` before publishing the unsigned Windows setup,
portable builds and `SHA256SUMS.txt`. Where it does not yet wire an engine
feature, this document says so explicitly.
