# alice

**The quiet browser.** A Rust policy engine and shell that upgrades, strips and
filters every request before it leaves the machine.

Live site: **the origin in [`origin.txt`](origin.txt)** — the platform URL today, `https://alice.computer` once it is registered and attached.
Engine: `alice-core 1.0.0` · codename **Aurora** · Windows · macOS · Linux

---

## What this is

Alice is built on one rule: a browser should not be a funnel. There is no
account, no sync, no telemetry, no ad network and no remote rule service.

The project has two halves:

| | |
| --- | --- |
| **`alice-core`** | A dependency-free Rust engine that parses URLs, resolves the omnibox, removes tracking parameters, blocks ad/tracker/telemetry hosts, shapes request headers, partitions storage and bounds the cache. |
| **`alice`** | The shell. It owns the process, the command line and the window backend, and asks the engine for a decision before it navigates. |

The split is the design. The privacy promise lives in a crate small enough to
read in one sitting, with an empty dependency tree, so there is nothing else to
trust.

## Status

Engine: complete, tested, benchmarked. 62 tests pass, plus 11 in-app checks.

Shell: command-line audit, destination launch and filter statistics work today.
The embedded native webview backend is **not** wired in this build: it needs
`windows-rs` `raw-dylib` import libraries, and the Windows GNU toolchain on the
build machine ships a `dlltool` that cannot be spawned (see
[`docs/BUILDING.md`](docs/BUILDING.md)). On Windows the shell launches the
system WebView2 in a disposable app window instead, with the engine's decision
applied first.

No signed installers are published yet. Alice builds from source in about a
minute.

## Quick start

```bash
git clone https://github.com/fuvji/alice
cd alice
./scripts/build.sh test        # 62 tests
./scripts/build.sh release     # stripped release binary
./target/release/alice --self-check
./scripts/verify.sh            # tests, build, in-app checks, benchmarks, live site
```

Run the browser with the shortcut in this folder:

- **Alice Browser.cmd** — double-click it, or pass a destination:
  `"Alice Browser.cmd" https://example.com`.
- **Alice Browser.lnk** — the same launcher as a Windows shortcut, created by
  `scripts/make-shortcut.ps1`.

The launcher builds the release binary if it is missing, then applies policy and
opens the destination in a Chromium app-mode window (Helium, Edge or Chrome)
with a fresh disposable profile.
Old profiles are pruned only after a week, only when no browser holds the
profile's lockfile, and only when no Edge process names the profile on its
command line, so pruning cannot remove a window that is still open.

Inspect a single request without opening anything:

```bash
./target/release/alice --audit "http://shop.example/checkout?utm_source=mail&fbclid=x&id=7"
```

```
input        http://shop.example/checkout?utm_source=mail&fbclid=x&id=7
resolved     http://shop.example/checkout?utm_source=mail&fbclid=x&id=7
kind         navigation

document                        ALLOW            https://shop.example/checkout?id=7
                                 upgraded to https
                                 removed 2 tracking parameters
securepubads.g.doubleclick.net  BLOCK (ad)       https://securepubads.g.doubleclick.net/tag/js/gpt.js
www.google-analytics.com        BLOCK (tracker)  https://www.google-analytics.com/collect?v=1
cdn.example.net                 ALLOW            https://cdn.example.net/app.js

filter set   273 hosts · 12 cosmetic
session      4 requests · 2 blocked · 2 trackers removed · 1 upgraded
```

## Measured performance

`cargo run --release -p alice-core --bin alice-bench`
Windows · x86_64 · Rust 1.99.1 · release profile · one operation per iteration,
black-boxed, after warm-up.

| Operation | Path | Time | Throughput |
| --- | --- | ---: | ---: |
| Filter decision, blocked host | one gate probe, shallow rule | **34.4 ns** | 29.1 M/s |
| Filter decision, clean host | one gate probe, no allocation | **17.1 ns** | 58.5 M/s |
| URL parse | path and query in one owned target buffer | **233 ns** | 4.3 M/s |
| Intercept, rewritten navigation | owned target copy, strip in place, upgrade, decide | **174 ns** | 5.8 M/s |
| Intercept, clean subresource | borrowed URL, no copy | **60.1 ns** | 16.6 M/s |
| Cache hit, 2 KiB entry | recycled arena key, no allocation | **43.0 ns** | 23.3 M/s |

Each row runs 200,000–2,000,000 iterations after a 10% warm-up; three runs at
high process priority, median published (`scripts/bench.ps1`). The release
binary is 430 KB (440,832 B). Publish the host with any number you quote.

## The request funnel

Every request goes through the same five steps, in this order:

1. **HTTPS upgrade** — before any other component sees the URL.
2. **Tracking removal** — `utm_*`, `fbclid`, `gclid`, `msclkid`, `mc_eid`,
   `_hsenc`, `igshid` and 40 more, stripped in a single pass.
3. **Filter decision** — 273 host rules. A two-label gate answers or rejects the
   request in one probe; only hosts under a subtree with deeper rules walk the
   suffix chain. No regex, no allocation. `@@||` exceptions win. Documents pass
   ad rules so a deliberate navigation still lands; telemetry is refused at
   every resource type.
4. **Header shaping** — `DNT: 1`, `Sec-GPC: 1`, referrer withheld cross-site,
   every `Sec-CH-UA-*` client hint removed. Both header lists are static, so a
   plan is two pointer writes.
5. **Storage partition** — double-keyed to the top-level site.

The decision borrows the request URL unless a rule actually rewrote it, so a
clean subresource allocates nothing.

## Privacy

| Behaviour | Alice |
| --- | --- |
| Telemetry or usage pings | never sent |
| Crash reports | never sent |
| Account, sign-in, sync | does not exist |
| Remote search suggestions | not implemented |
| Third-party cookies | partitioned, cleared on exit |
| Client hints | stripped from every request |
| Referrer to another site | withheld |
| Filter-list updates | manual, opt-in, identifier-free |

Full detail: [`docs/PRIVACY.md`](docs/PRIVACY.md).

## Design language

Light blue aurora behind acrylic glass. Type is thin — 200 and 300, never bold.
Every corner is a curve; no squares, no plate behind the mark. The interface
is one inline document with no web fonts, no icon library and no third-party
request.

The website in [`site/`](site/) is that language applied: one file, inline CSS
and JS, strict CSP, zero external origins.

## Project layout

```
crates/alice-core/       engine, zero dependencies
  src/url.rs             strict URL parser
  src/omnibox.rs         local URL-vs-search resolution
  src/filter.rs          host-rule engine + fast hasher
  src/privacy.rs         de-tracking, headers, partitions
  src/cache.rs           byte-bounded LRU with secure wipe
  src/session.rs         the request funnel
  assets/blocklist.txt   273 hosts · 12 cosmetic rules
  src/bin/alice-bench.rs measurement binary
crates/alice-shell/      CLI, launcher, filter stats
site/                    single-file website
deploy/worker.js         asset worker with strict CSP
docs/                    architecture, privacy, building
scripts/                 build and filter-update wrappers
```

## Tests

```
cargo test -p alice-core
```

62 tests: URL edge cases, omnibox resolution, tracker stripping, header policy,
partition keys, filter exceptions, gate/category agreement under duplicate
rules, LRU eviction, cache wipe, arena slot recycling, shared URL components,
one owned target buffer for path and query, in-place query filtering, a fresh
profile directory per launch, lock-safe profile pruning, command-line profile
matching, a single site origin, and end-to-end policy flows over a realistic
page load.

`alice --self-check` runs 11 more checks inside the shipped binary against the
shipped filter set, so a broken list or regressed funnel fails before a window
opens.

## Roadmap

- Native embedded webview backend per platform, with per-request interception
  wired to `FilterEngine`.
- Cosmetic filter updates that do not restart the shell.
- Signed installers with reproducible builds.
- A fuzzer for `Url::parse` and the filter parser.
- Session reports that show exactly what was refused, per site.

## Honest limits

- Alice is a shell over the platform webview, not a new rendering engine.
- Network-level blocking depends on what the platform webview exposes. Alice
  does not perform TLS interception and never will.
- Alice removes profiling surfaces; it does not route traffic through an
  anonymity network and does not claim to defeat a global adversary.
- The bundled filter set is a curated starter set, not a full EasyList mirror.
- No binaries are published yet.

## Licence

Proprietary, all rights reserved. Documentation in this repository is readable
for evaluation. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

Website: the origin in `origin.txt` (one edit switches the app home, launcher and site display).
