# Building

## Requirements

- Rust stable (edition 2021).
- A linker for the host triple:
  - Windows: `x86_64-pc-windows-gnu` with rustup's self-contained `dlltool`, or
    MSVC Build Tools with `x86_64-pc-windows-msvc`.
  - macOS: Xcode command line tools.
  - Linux: `build-essential`.
- For the native Windows app: a complete **Microsoft Edge WebView2 Runtime**.
  Alice locates it automatically; install it from
  <https://developer.microsoft.com/microsoft-edge/webview2/> if needed. The
  per-user installer does not require administrator rights.

## Commands

```bash
./scripts/build.sh debug      # fast build
./scripts/build.sh release    # LTO, stripped, panic=abort
./scripts/build.sh test       # full test suite
./scripts/build.sh bench      # engine micro-benchmarks
```

On Windows, after a release build:

```powershell
./scripts/package.ps1         # dist/: Setup, Portable EXE, ZIP, CLI, SHA256SUMS
./scripts/install.ps1         # per-user Start Menu + Desktop + App Paths + search
./scripts/test-find.ps1       # repeatable find-in-page runtime proof
./scripts/test-traffic.ps1    # ad/tracker/telemetry + rewrite proof
./scripts/test-headers.ps1    # header-shaping proof against a raw socket
./scripts/test-idle.ps1       # tab suspend/resume + script pause proof
./scripts/test-cosmetic.ps1   # live cosmetic-rule hiding proof
./scripts/update.ps1          # pull, rebuild and reinstall
```

`install.ps1` copies `alice-app.exe` to `%LOCALAPPDATA%\Alice\App\Alice.exe`,
adds the CLI, icon and documents, writes `Alice.lnk` shortcuts under the current
user's Start Menu and Desktop (pass `-NoDesktop` to skip the Desktop shortcut)
and registers `Alice.exe` under
`HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths`. It needs no
administrator rights. Windows search indexes the shortcut.

## Downloads and releases

`scripts/package.ps1` builds `dist/Alice-Portable.exe`, `dist/Alice-Portable.zip`,
`dist/alice-cli.exe` and `dist/SHA256SUMS.txt`, and builds
`dist/Alice-Setup.exe` from `installer/alice.iss` when Inno Setup 6 is
installed (`ISCC.exe` on PATH, in `Program Files`, or set in `ISCC`). The
installer version comes from `crates/alice-core/Cargo.toml`; `SHA256SUMS.txt`
is written with LF line endings so `sha256sum -c SHA256SUMS.txt` works on every
platform. Use
`-SkipBuild` to reuse existing release binaries and `-NoInstaller` on a machine
without Inno Setup. The setup program is per-user, installs to
`%LOCALAPPDATA%\Alice\App`, and creates Start Menu, Desktop and App Paths
entries plus an uninstaller.

Pushing a `v*` tag runs `.github/workflows/release.yml`: workspace tests in
release mode, release build, `alice --self-check`, Inno Setup install, packaging,
artifact verification, a silent install/uninstall smoke test, artifact upload
and a GitHub release with the five files. Running the workflow manually builds
and checks the artifacts without publishing. The website links to
`https://github.com/fuvji/alice/releases/latest/download/<file>`.

The downloads are not code-signed yet; SmartScreen can warn on first launch.

`test-find.ps1` runs the app with an isolated `ALICE_DATA_DIR` and the
`--find-check` flag, so it never touches the real profile and skips the
single-instance guard. `test-cosmetic.ps1` uses `--cosmetic-check` the same
way, and `test-idle.ps1` uses `--idle-check` with two local URLs.
`test-headers.ps1`, `test-idle.ps1` and `test-cosmetic.ps1` share the
raw-socket HTTP fixture helper in `scripts/lib/http-server.ps1`.

The native app is `target/release/alice-app.exe`; the audit/self-check CLI is
`target/release/alice.exe`. **Alice Browser.lnk** (through the console-free
`Alice Browser.vbs`) launches the app. **Alice Browser.cmd** is a developer
fallback that builds in a console window.

The native window is Win32 + WebView2 and therefore Windows-only in this build.
The `alice-core` engine and the `alice` audit/CLI are portable and build on
macOS, Linux and SteamOS with the same `scripts/build.sh release`; those
platforms currently use `open` or `xdg-open` for the window handoff. The website
detects the visitor's OS and architecture locally and offers the Windows x64
setup and portable downloads first, with source build steps elsewhere.

Or directly:

```bash
cargo test -p alice-core
cargo run --release -p alice-core --bin alice-bench
```

## Windows + GNU toolchain

`rustc` on `x86_64-pc-windows-gnu` invokes `dlltool` when a crate uses
`raw-dylib`. rustup ships it inside the toolchain but leaves it off `PATH`.
Alice's native app deliberately avoids that path: it declares the small Win32
and WebView2 surface itself and links against the import libraries in
`lib/rustlib/x86_64-pc-windows-gnu/lib/self-contained`, so it needs no
assembler.

```
$(rustc --print sysroot)/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained
```

`scripts/build.sh` prepends that directory automatically:

```bash
export PATH="$(rustc --print sysroot)/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained:$PATH"
```

## Profile

Release builds use:

```toml
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
```

That is the difference between a browser that ships a runtime and one that ships
a decision engine.

## Updating filter data

```bash
./scripts/update-filters.sh   # opt-in uBlock Origin lists, no identifier
./scripts/build.sh test
```

`scripts/update-filters.sh` merges uBlock Origin's `filters`, `privacy`,
`badware` and `resource-abuse` lists into host-anchored rules and compiles
plain-CSS site-scoped cosmetic rules (`domain##selector`) from the annoyances
lists, so cookie notices and overlays are hidden per site. It keeps the
hand-written Alice sections above the generated marker and drops generated
subdomains already covered by a hand rule, which keeps the first-category
answer stable and the startup parse small. Path and wildcard rules are skipped,
never widened; procedural cosmetic selectors are skipped too. A network rule
is kept only when its options leave the host scope intact (`$all`, `$doc`,
`$important`, `$third-party`, `$3p`); rules scoped by resource type, domain,
path, redirect, CSP or removeparam and `@@` exceptions are skipped. The current
set is 3,657 host rules (273 hand-written, 3,384 from the lists), 12 generic
selectors and 1,860 site-scoped rules.

## Icon

`runtime/alice.ico` is generated from the same arc-and-dot mark as the site:

```powershell
./scripts/make-icon.ps1
```

It writes 16–256 px 32-bit DIB entries with a fully transparent background. Do
not add a disc or plate behind the mark; the mark must sit on the taskbar and
Start menu by itself.

## Checking a machine

```bash
cargo run --release -p alice-core --bin alice-bench
```

Publish the host line with any result you quote. A number without a machine is
not a benchmark.
