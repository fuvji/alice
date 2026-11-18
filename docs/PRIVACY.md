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
| Ad or tracker requests | refused by the engine for typed and top-level navigations; subresource interception is not yet wired |
| Third-party cookies | not yet controlled by Alice; platform WebView2 default applies |
| Fingerprint-enriching client hints | removed by the engine for typed navigations; native request interception is partial |
| Referrer to another site | withheld by the engine for typed navigations; native request interception is partial |
| Background update check | none in the binary |

## What leaves the machine

The `alice-core` engine applies this policy to a request:

1. The URL is upgraded to HTTPS where possible.
2. Tracking parameters are removed.
3. Ad, tracker and telemetry hosts are refused.
4. Headers are reduced: `DNT: 1`, `Sec-GPC: 1`, no referrer cross-site, no
   `Sec-CH-UA-*` client hints.

In the native app, typed address-bar navigations run steps 1–3. Top-level page
links are checked against the host filter. Steps 4 and the storage partition
are not yet wired into WebView2, and subresources (images, scripts, frames)
still follow WebView2 defaults. The **Honest limits** section of the README
lists this gap.

Filter-list updates are the one optional outbound request. They are manual
(`scripts/update-filters.sh`), fetch plain text, and carry no identifier.

## What the operating system still does

Alice uses the platform webview. The OS may update that webview on its own
schedule, and OS-level services are outside Alice's control. Alice does not
configure WebView2's own telemetry or update behavior; it does not pretend to
contain the operating system.

## Fingerprinting

The engine reduces the surface it can control: client hints are removed, the
referrer is withheld cross-site, storage is partitioned per top-level site, and
cosmetic filtering does not depend on remote rules. The native shell does not
spoof the user agent or canvas output, because inconsistent spoofing is itself
a fingerprint and it breaks sites. Real resistance to fingerprinting requires
Tor Browser-style uniformity across all users; Alice does not claim it.

## Data at rest

- Engine session cache: in memory, byte-bounded, overwritten before release.
- Cookies and site storage: owned by the persistent WebView2 profile at
  `%LOCALAPPDATA%\Alice\WebView2`; delete that folder to reset it. They are not
  cleared on exit in this build.
- Native app log: a local operational log at `%LOCALAPPDATA%\Alice\app.log`
  records runtime selection, tab open/close/reload events and the URLs loaded in
  tabs. It is never uploaded and can be deleted at any time.
- No Alice database, no Alice history file and no account in the default
  configuration.

## Verifying these claims

Every engine claim above maps to code in `crates/alice-core`:

- `session.rs` — the request funnel.
- `privacy.rs` — parameter lists and header plan.
- `filter.rs` — what is refused and why.
- `cache.rs` — byte accounting and wipe.

The engine has no dependencies, so there is nothing else to audit. The native
app is a separate, small Win32/WebView2 shell in `crates/alice-app`; where it
does not yet wire an engine feature, this document says so explicitly.
