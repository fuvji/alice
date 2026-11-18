# Building

## Requirements

- Rust stable (edition 2021).
- A linker for the host triple:
  - Windows: `x86_64-pc-windows-gnu` with rustup's self-contained `dlltool`, or
    MSVC Build Tools with `x86_64-pc-windows-msvc`.
  - macOS: Xcode command line tools.
  - Linux: `build-essential`.
- Optional, for the native window backend: the platform webview runtime
  (WebView2 on Windows, WebKitGTK on Linux).

## Commands

```bash
./scripts/build.sh debug      # fast build
./scripts/build.sh release    # LTO, stripped, panic=abort
./scripts/build.sh test       # full test suite
./scripts/build.sh bench      # engine micro-benchmarks
```

Or directly:

```bash
cargo test -p alice-core
cargo run --release -p alice-core --bin alice-bench
```

## Windows + GNU toolchain

`rustc` on `x86_64-pc-windows-gnu` invokes `dlltool` when a crate uses
`raw-dylib`. rustup ships it inside the toolchain but leaves it off `PATH`:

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
