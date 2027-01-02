//! Windows cleanup for `Uninstall Alice.exe`. Standard library only: process
//! control goes through `taskkill`, `tasklist`, `reg` and `cmd`, so the helper
//! adds no dependencies to the workspace.

use std::ffi::OsString;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// Registry keys Alice creates (see `register_default_browser` in alice-app)
/// and the values it sets outside those keys.
const REGISTRY_KEYS: [&str; 3] = [
    r"HKCU\Software\Clients\StartMenuInternet\Alice",
    r"HKCU\Software\Classes\AliceHTML",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe",
];

fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    PathBuf::from(root).join("System32").join(name)
}

fn hidden(program: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

fn run_quiet(program: &Path, args: &[&str]) {
    let _ = hidden(program, args).status();
}

/// Copy the installed helper to `%TEMP%` and start the copy with
/// `--cleanup <install dir>`. The installed exe and its folder stay unlocked
/// for deletion while the copy runs.
pub fn relaunch() -> std::io::Result<()> {
    let current = std::env::current_exe()?;
    let install_dir = current
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let copy = std::env::temp_dir().join(format!("alice-uninstall-{}.exe", std::process::id()));
    fs::copy(&current, &copy)?;
    let mut command = Command::new(&copy);
    command.arg("--cleanup").arg(&install_dir);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    command.spawn()?;
    Ok(())
}

/// True while a task named `Alice.exe` is listed by `tasklist`. The CSV
/// output starts each task line with its quoted image name, so the check does
/// not depend on the Windows display language.
fn alice_running(tasklist: &Path) -> bool {
    let mut command = Command::new(tasklist);
    command
        .args(["/NH", "/FO", "CSV", "/FI", "IMAGENAME eq Alice.exe"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    match command.output() {
        Ok(output) => String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line.trim_start().starts_with("\"Alice.exe\"")),
        Err(_) => false,
    }
}

/// Stop every Alice process and wait briefly until none is left, so the
/// uninstaller and the folder deletes are not blocked by open files.
fn kill_alice() {
    let taskkill = system32("taskkill.exe");
    let tasklist = system32("tasklist.exe");
    for image in ["Alice.exe", "Alice Browser.exe"] {
        run_quiet(&taskkill, &["/F", "/T", "/IM", image]);
    }
    for _ in 0..20 {
        if !alice_running(&tasklist) {
            break;
        }
        run_quiet(&taskkill, &["/F", "/T", "/IM", "Alice.exe"]);
        thread::sleep(Duration::from_millis(200));
    }
}

fn run_inno_uninstaller(install_dir: &Path) {
    let uninstaller = install_dir.join("unins000.exe");
    if !uninstaller.is_file() {
        return;
    }
    let _ = hidden(
        &uninstaller,
        &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"],
    )
    .status();
}

/// Delete the per-user keys Alice's browser registration and the installer
/// write, plus the per-exe fullscreen compatibility value.
fn delete_registry(install_dir: &Path) {
    let reg = system32("reg.exe");
    for key in REGISTRY_KEYS {
        run_quiet(&reg, &["delete", key, "/f"]);
    }
    run_quiet(
        &reg,
        &[
            "delete",
            r"HKCU\Software\RegisteredApplications",
            "/v",
            "Alice",
            "/f",
        ],
    );
    if let Some(exe) = install_dir.join("Alice.exe").to_str() {
        run_quiet(
            &reg,
            &[
                "delete",
                r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers",
                "/v",
                exe,
                "/f",
            ],
        );
    }
}

fn remove_file(path: &Path) {
    if path.is_file() {
        let _ = fs::remove_file(path);
    }
}

fn remove_tree(dir: &Path) {
    if dir.is_dir() {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Remove the Start Menu group, the Desktop shortcuts and taskbar or Start
/// pins, including the legacy "Alice Browser" names older builds used.
fn remove_shortcuts() {
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let programs = appdata.join(r"Microsoft\Windows\Start Menu\Programs");
        remove_tree(&programs.join("Alice"));
        remove_tree(&programs.join("Alice Browser"));
        remove_file(&programs.join("Alice.lnk"));
        remove_file(&programs.join("Alice Browser.lnk"));
        let pinned = appdata.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned");
        remove_file(&pinned.join(r"TaskBar\Alice.lnk"));
        remove_file(&pinned.join(r"StartMenu\Alice.lnk"));
        remove_file(&pinned.join(r"TaskBar\Alice Browser.lnk"));
        remove_file(&pinned.join(r"StartMenu\Alice Browser.lnk"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        let desktop = profile.join("Desktop");
        remove_file(&desktop.join("Alice.lnk"));
        remove_file(&desktop.join("Alice Browser.lnk"));
    }
    if let Some(public) = std::env::var_os("PUBLIC").map(PathBuf::from) {
        let desktop = public.join("Desktop");
        remove_file(&desktop.join("Alice.lnk"));
        remove_file(&desktop.join("Alice Browser.lnk"));
    }
}

/// Delete a folder, retrying while a just-stopped process or the Inno
/// uninstaller still holds a handle inside it.
fn remove_tree_retry(dir: &Path) {
    if dir.as_os_str().is_empty() {
        return;
    }
    for _ in 0..40 {
        if !dir.exists() {
            return;
        }
        let _ = fs::remove_dir_all(dir);
        if !dir.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(250));
    }
    let _ = fs::remove_dir_all(dir);
}

/// Remove `%LOCALAPPDATA%\Alice` (WebView2 profile, settings, bookmarks,
/// icons, logs, update files and the default install folder `App` inside it)
/// and, when the installer used another folder, that install folder too.
fn remove_folders(install_dir: Option<&Path>) {
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        remove_tree_retry(&local.join("Alice"));
    }
    if let Some(dir) = install_dir {
        if !dir.as_os_str().is_empty() {
            remove_tree_retry(dir);
            // A custom folder with a leftover empty parent (for example the
            // `Alice` parent of `Alice\App`) is removed when it is empty.
            if let Some(parent) = dir.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}

/// Delete the temporary copy of this helper after the process exits.
fn schedule_self_delete() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let mut command = Command::new(system32("cmd.exe"));
    command.arg("/C");
    command.raw_arg(format!(
        "ping -n 3 127.0.0.1 >NUL & del /F /Q \"{}\"",
        current.display()
    ));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let _ = command.spawn();
}

/// Full cleanup, run by the `%TEMP%` copy of this helper.
pub fn cleanup(install_dir: Option<&str>) {
    let install = install_dir
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty());
    kill_alice();
    if let Some(dir) = install.as_deref() {
        run_inno_uninstaller(dir);
    }
    delete_registry(install.as_deref().unwrap_or_else(|| Path::new("")));
    remove_shortcuts();
    remove_folders(install.as_deref());
    schedule_self_delete();
}
