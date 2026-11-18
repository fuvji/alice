# alice

**The quiet browser.** A Rust policy engine and shell that upgrades, strips and
filters every request before it leaves the machine.

Live site: **https://alice-nb1tvs.freebuff.site**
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

Engine: complete, tested, benchmarked. 43 tests pass.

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
./scripts/build.sh test        # 43 tests
./scripts/build.sh release     # stripped release binary
./scripts/build.sh bench       # engine micro-benchmarks
```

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
| Filter decision, blocked host | suffix walk + hash probe | **55 ns** | 18.2 M/s |
| Filter decision, clean host | three misses, no allocation | **26 ns** | 38.4 M/s |
| URL parse | scheme, authority, host, query | **261 ns** | 3.8 M/s |
| Intercept, tracked navigation | upgrade + strip + decide + headers | **357 ns** | 2.8 M/s |
| Intercept, clean subresource | decide + headers + partition | **202 ns** | 4.9 M/s |

The release binary is 307 KB. Publish the host with any number you quote.

## The request funnel

Every request goes through the same five steps, in this order:

1. **HTTPS upgrade** — before any other component sees the URL.
2. **Tracking removal** — `utm_*`, `fbclid`, `gclid`, `msclkid`, `mc_eid`,
   `_hsenc`, `igshid` and 40 more, stripped in place.
3. **Filter decision** — 273 host rules, matched by walking suffixes against one
   flat map. No regex, no allocation. `@@||` exceptions win. Documents pass ad
   rules so a deliberate navigation still lands; telemetry is refused at every
   resource type.
4. **Header shaping** — `DNT: 1`, `Sec-GPC: 1`, referrer withheld cross-site,
   every `Sec-CH-UA-*` client hint removed.
5. **Storage partition** — double-keyed to the top-level site.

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

43 tests: URL edge cases, omnibox resolution, tracker stripping, header policy,
partition keys, filter exceptions, LRU eviction, cache wipe, and end-to-end
policy flows over a realistic page load.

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

Website: https://alice-nb1tvs.freebuff.site
