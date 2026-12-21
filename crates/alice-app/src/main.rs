#![cfg_attr(windows, windows_subsystem = "windows")]

//! Alice's native window. The implementation is Windows-only; the CLI remains
//! the cross-platform entry point.

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod webview2;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
mod update;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "Alice's native window is Windows-only in this build. Use `alice` for the audit CLI."
    );
}
