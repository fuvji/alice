# Privacy

This document describes what Alice does with data. It is deliberately short,
because Alice collects nothing.

## What Alice never does

| Behaviour | Alice |
| --- | --- |
| Telemetry or usage pings | never sent |
| Crash reports | never sent |
| Account, sign-in, sync | does not exist |
| Remote search suggestions | not implemented |
| Remote font or asset loading in chrome | none; the UI ships inline |
| Ad or tracker requests | blocked before they leave the engine |
| Third-party cookies | partitioned, then cleared on exit |
| Fingerprint-enriching client hints | stripped from every request |
| Referrer to another site | withheld |
| Background update check | none in the binary |

## What leaves the machine

Only the requests needed to load pages you ask for, after policy is applied:

1. The URL is upgraded to HTTPS where possible.
2. Tracking parameters are removed.
3. Ad, tracker and telemetry hosts are refused.
4. Headers are reduced: `DNT: 1`, `Sec-GPC: 1`, no referrer cross-site, no
   `Sec-CH-UA-*` client hints.

Filter-list updates are the one optional outbound request. They are manual
(`scripts/update-filters.sh`), fetch plain text, and carry no identifier.

## What the operating system still does

Alice uses the platform webview. The OS may update that webview on its own
schedule, and OS-level services are outside Alice's control. Alice disables the
webview's own telemetry surfaces where the platform exposes a switch, but it
does not pretend to contain the operating system.

## Fingerprinting

Alice reduces the surface it can control: client hints are removed, the
referrer is withheld cross-site, storage is partitioned per top-level site, and
cosmetic filtering does not depend on remote rules. Alice does not spoof the
user agent or canvas output, because inconsistent spoofing is itself a
fingerprint and it breaks sites. Real resistance to fingerprinting requires
Tor Browser-style uniformity across all users; Alice does not claim it.

## Data at rest

- Session cache: in memory, byte-bounded, overwritten before release.
- Cookies and site storage: owned by the platform webview; Alice requests
  in-memory or cleared-on-exit profiles where the platform supports it.
- No Alice database, no Alice log file, no Alice history file in the default
  configuration.

## Verifying these claims

Every claim above maps to code in `crates/alice-core`:

- `session.rs` — the request funnel.
- `privacy.rs` — parameter lists and header plan.
- `filter.rs` — what is refused and why.
- `cache.rs` — byte accounting and wipe.

The engine has no dependencies, so there is nothing else to audit.
