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

The native app is `target/release/alice-app.exe`; the audit/self-check CLI is
`target/release/alice.exe`. **Alice Browser.lnk** (through the console-free
`Alice Browser.vbs`) launches the app. **Alice Browser.cmd** is a developer
fallback that builds in a console window.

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
./scripts/update-filters.sh   # opt-in, no identifier sent
./scripts/build.sh test
```

## Checking a machine

```bash
cargo run --release -p alice-core --bin alice-bench
```

Publish the host line with any result you quote. A number without a machine is
not a benchmark.
