//! `Uninstall Alice.exe`: the uninstaller installed with Alice's Inno Setup
//! package. It does what the in-app uninstall path promises and Inno's
//! `unins000.exe` alone does not finish by itself:
//!
//! 1. the first start copies this helper to `%TEMP%` and runs the copy with
//!    `--cleanup <install dir>`, then exits, so the install folder (including
//!    the installed copy of this helper) can be removed;
//! 2. the cleanup copy stops every `Alice.exe` process, runs
//!    `<install dir>\unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`
//!    and waits for it;
//! 3. it deletes Alice's per-user registry keys (`StartMenuInternet\Alice`,
//!    `Classes\AliceHTML`, `App Paths\Alice.exe`, the `RegisteredApplications`
//!    value `Alice` and the `AppCompatFlags\Layers` value for Alice.exe), the
//!    whole `%LOCALAPPDATA%\Alice` data and install folder, the install folder
//!    itself and the Start Menu, Desktop and taskbar shortcuts;
//! 4. it removes its own temporary copy.
//!
//! Only the Windows build does work; other targets compile a stub so the
//! workspace check passes everywhere.

#![cfg_attr(not(windows), allow(dead_code))]
// No console window flashes when the shortcut, Explorer or Settings starts it.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_cleanup;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    {
        if args.first().map(String::as_str) == Some("--cleanup") {
            let install_dir = args.get(1).map(String::as_str);
            windows_cleanup::cleanup(install_dir);
            return;
        }
        match windows_cleanup::relaunch() {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("Alice could not start the uninstall cleanup: {error}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        eprintln!("The Alice uninstaller runs on Windows only.");
        std::process::exit(1);
    }
}
