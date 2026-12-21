//! Alice shell.
//!
//! The shell is the only part of Alice that touches the outside world. It owns
//! the process, resolves the command line, and asks `alice-core` what a request
//! is allowed to do. Keeping this file small is the point: every privacy claim
//! is enforced one layer down, in a crate with no dependencies.

use std::process::ExitCode;

use alice_core::{
    omnibox::{resolve, Resolution},
    ResourceType, Session, Settings, Url, CODENAME, VERSION,
};

const USAGE: &str = "\
alice — the quiet browser

usage:
  alice                     open the browser
  alice <url|search>        open a destination
  alice --audit <url>       show exactly what Alice would do with a request
  alice --self-check        run the engine's in-app acceptance checks
  alice --stats             print filter database counters
  alice --version           print version and codename
  alice --help              this text

Every decision is made locally. Alice has no account system and sends no
telemetry; see docs/PRIVACY.md.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => open(alice_core::site_origin()),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("alice {VERSION} ({CODENAME})");
            println!("engine: alice-core {VERSION}");
            println!("target: {}-{}", std::env::consts::OS, std::env::consts::ARCH);
            ExitCode::SUCCESS
        }
        Some("--self-check") => self_check(),
        Some("--stats") => {
            let session = Session::new(Settings::strict());
            let stats = session.filter_stats();
            println!("filter rules        {}", stats.rules);
            println!("exceptions          {}", stats.exceptions);
            println!("cosmetic selectors  {}", stats.cosmetic);
            println!("site cosmetic rules {}", stats.site_cosmetic);
            println!("skipped rules       {}", stats.unsupported);
            ExitCode::SUCCESS
        }
        Some("--audit") => match args.get(1) {
            Some(target) => audit(target),
            None => {
                eprintln!("alice: --audit needs a URL");
                ExitCode::from(2)
            }
        },
        Some(flag) if flag.starts_with('-') => {
            eprintln!("alice: unknown option {flag}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Some(target) => open(target),
    }
}

/// Resolve, apply policy, then hand the destination to the platform launcher.
/// Windows uses the native Win32 app; macOS and Linux open a Chromium-family
/// app window with a disposable profile, or the system browser as a fallback.
fn open(target: &str) -> ExitCode {
    let destination = match resolve(target) {
        Some(Resolution::Navigate(url)) => url,
        Some(Resolution::Search { url, .. }) => url,
        None => {
            eprintln!("alice: nothing to open");
            return ExitCode::from(2);
        }
    };
    let mut session = Session::new(Settings::strict());
    let decision = session.intercept(&destination, ResourceType::Document, None);
    if decision.is_blocked() {
        eprintln!("alice: refused {}", decision.url);
        return ExitCode::from(3);
    }

    println!("alice {VERSION} ({CODENAME})");
    println!("destination  {}", decision.url.as_ref());
    println!(
        "policy       allowed · {} hosts in filter set",
        session.filter_stats().rules
    );
    match launch(&decision.url.to_string()) {
        Ok(()) => {
            #[cfg(target_os = "windows")]
    println!("window       Chromium app mode · disposable profile");
    #[cfg(not(target_os = "windows"))]
    println!("window       Chromium app mode · disposable profile (or system default browser)");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("alice: could not open a window: {err}");
            ExitCode::from(4)
        }
    }
}

/// Hand the destination to the platform webview in a disposable profile.
///
/// On Windows this opens a Chromium app-mode window (Helium, Edge or Chrome)
/// with a brand-new profile directory. Pruning runs before the directory is
/// created, so a launch never competes with its own profile. A native embedded
/// backend can replace this function without touching the engine or the CLI.
#[cfg(target_os = "windows")]
fn launch(url: &str) -> std::io::Result<()> {
    use std::path::PathBuf;
    use std::process::Command;

    let profile = fresh_profile()?;

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        candidates.push(local.join(r"imput\Helium\Application\chrome.exe"));
        candidates.push(local.join(r"Google\Chrome\Application\chrome.exe"));
        candidates.push(local.join(r"Chromium\Application\chrome.exe"));
    }
    candidates.extend([
        PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
        PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
    ]);

    for path in candidates {
        if path.exists() {
            Command::new(path)
                .arg(format!("--app={url}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .args([
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-sync",
                    "--disable-background-networking",
                ])
                .spawn()?;
            return Ok(());
        }
    }

    Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .map(|_| ())
}

/// Create a new, never-reused profile directory for this launch.
#[cfg(target_os = "windows")]
fn fresh_profile() -> std::io::Result<std::path::PathBuf> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let base = std::env::temp_dir();
    prune_profiles(&base);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let profile = base.join(format!("alice-profile-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&profile)?;
    Ok(profile)
}

/// True when a browser still holds this profile's `lockfile`.
///
/// Edge opens the profile lock for the lifetime of the window. Requesting the
/// file with no sharing fails while that window is open, so pruning can never
/// remove a profile that is in use — even one older than the age cutoff.
#[cfg(target_os = "windows")]
fn lockfile_held(profile: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    unsafe extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut std::ffi::c_void,
            creation: u32,
            flags: u32,
            template: *mut std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }

    const GENERIC_READ: u32 = 0x8000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const INVALID_HANDLE_VALUE: *mut std::ffi::c_void = -1isize as *mut std::ffi::c_void;
    const ERROR_FILE_NOT_FOUND: u32 = 2;

    let lockfile = profile.join("lockfile");
    let wide: Vec<u16> = lockfile
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            0,
            ptr::null_mut(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: the call just failed, so there is no handle to close.
        let error = unsafe { GetLastError() };
        // Any failure other than "no lockfile" is treated as in use.
        return error != ERROR_FILE_NOT_FOUND;
    }
    // SAFETY: `handle` is valid and owned by this function.
    unsafe {
        CloseHandle(handle);
    }
    false
}

/// True when a profile is in use, by lockfile or by a live process that names
/// it on its command line. Unknown failures count as "in use".
#[cfg(target_os = "windows")]
fn profile_in_use(profile: &std::path::Path) -> bool {
    let debug = std::env::var_os("ALICE_PRUNE_DEBUG").is_some();
    let locked = lockfile_held(profile);
    // The process check is the fallback when no lockfile is held. In debug
    // builds it always runs so a live window can be seen by both checks.
    let referenced = if locked && !debug {
        false
    } else {
        process_references(profile)
    };
    if debug {
        eprintln!(
            "alice: profile {} locked={locked} referenced={referenced}",
            profile.display()
        );
    }
    locked || referenced
}

/// True when a running Edge process names this profile on its command line.
#[cfg(target_os = "windows")]
fn process_references(profile: &std::path::Path) -> bool {
    const SCRIPT: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
        $p=@(Get-CimInstance -ClassName Win32_Process | \
        Where-Object { $_.Name -eq 'msedge.exe' -or $_.Name -eq 'chrome.exe' }); \
        \"ALICE_COUNT=$($p.Count)\"; \
        $p | Select-Object -ExpandProperty CommandLine";

    let Ok(output) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
    else {
        // Cannot prove the profile is idle, so never prune it.
        return true;
    };
    if !output.status.success() {
        return true;
    }
    let processes = String::from_utf8_lossy(&output.stdout);
    if !processes.contains("ALICE_COUNT=") {
        // No trustworthy snapshot; treat the profile as in use.
        return true;
    }
    command_line_mentions(&processes, profile)
}

#[cfg(target_os = "windows")]
fn command_line_mentions(processes: &str, profile: &std::path::Path) -> bool {
    let needle = profile.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    processes
        .replace('/', "\\")
        .to_ascii_lowercase()
        .contains(&needle)
}

/// Cleanup of profiles left by earlier runs. A profile must be older than a
/// week *and* free of an active browser lock before it is removed.
#[cfg(target_os = "windows")]
fn prune_profiles(base: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with("alice-profile-")
        {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
            continue;
        };
        let stale = modified
            .elapsed()
            .map(|age| age.as_secs() > 7 * 24 * 60 * 60)
            .unwrap_or(false);
        let path = entry.path();
        if stale && !profile_in_use(&path) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    #[test]
    fn every_launch_gets_a_new_profile_directory() {
        let first = super::fresh_profile().expect("first profile");
        let second = super::fresh_profile().expect("second profile");
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert!(first.file_name().unwrap().to_string_lossy().starts_with("alice-profile-"));
        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }

    #[test]
    fn an_open_lockfile_blocks_pruning() {
        let profile = super::fresh_profile().expect("profile");
        let lockfile = profile.join("lockfile");
        std::fs::write(&lockfile, b"").expect("lockfile");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lockfile)
            .expect("hold lockfile");
        assert!(super::lockfile_held(&profile));
        drop(held);
        assert!(!super::lockfile_held(&profile));
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn command_lines_match_profile_paths() {
        let profile = std::path::Path::new(
            r"C:\Users\x\AppData\Local\Temp\alice-profile-7-123",
        );
        let command = r#"msedge.exe --app=https://example.com --user-data-dir=C:\Users\X\AppData\Local\Temp\alice-profile-7-123 --no-first-run"#;
        assert!(super::command_line_mentions(command, profile));
        assert!(!super::command_line_mentions(
            r"msedge.exe --user-data-dir=C:\Temp\alice-profile-8-999",
            profile
        ));
    }
}

/// A new disposable profile on macOS and Linux. Windows has its own cleaner
/// with lock checks; the other desktops use the system temp folder directly.
#[cfg(not(target_os = "windows"))]
fn fresh_profile() -> std::io::Result<std::path::PathBuf> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let profile = std::env::temp_dir().join(format!("alice-profile-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&profile)?;
    Ok(profile)
}

#[cfg(target_os = "macos")]
fn chromium_candidates() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = vec![
        "/Applications".into(),
        "$HOME/Applications".into(),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        roots[1] = home.join("Applications");
        roots.push(home.join("Library/Application Support/imput/Helium/Application"));
    }
    let bundle = |root: &std::path::Path, app: &str, exe: &str| root.join(app).join("Contents/MacOS").join(exe);
    let mut out = Vec::new();
    for root in &roots {
        out.push(bundle(root, "Helium.app", "Helium"));
        out.push(bundle(root, "Chromium.app", "Chromium"));
        out.push(bundle(root, "Google Chrome.app", "Google Chrome"));
        out.push(bundle(root, "Brave Browser.app", "Brave Browser"));
        out.push(bundle(root, "Microsoft Edge.app", "Microsoft Edge"));
    }
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn chromium_candidates() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Some(path) = std::env::var_os("PATH") else {
        return out;
    };
    const NAMES: &[&str] = &[
        "helium",
        "helium-browser",
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "brave-browser",
        "microsoft-edge",
        "microsoft-edge-stable",
        "vivaldi",
        "vivaldi-stable",
    ];
    for dir in std::env::split_paths(&path) {
        for name in NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                out.push(candidate);
            }
        }
    }
    out
}

/// Open an app-mode window in a disposable profile, with a system fallback.
#[cfg(target_os = "macos")]
fn launch(url: &str) -> std::io::Result<()> {
    let profile = fresh_profile()?;
    for path in chromium_candidates() {
        if path.exists() {
            return std::process::Command::new(path)
                .arg(format!("--app={url}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .args([
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-sync",
                    "--disable-background-networking",
                ])
                .spawn()
                .map(|_| ());
        }
    }
    std::process::Command::new("open")
        .arg(url)
        .spawn()
        .map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch(url: &str) -> std::io::Result<()> {
    let profile = fresh_profile()?;
    for path in chromium_candidates() {
        return std::process::Command::new(path)
            .arg(format!("--app={url}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--class=Alice",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-background-networking",
            ])
            .spawn()
            .map(|_| ());
    }
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map(|_| ())
}

/// In-app acceptance checks. These run the shipped binary against the shipped
/// filter set, so a broken rule file or a regressed funnel fails the build
/// before a window is ever opened.
fn self_check() -> ExitCode {
    let mut failures = 0u32;
    let mut check = |name: &str, ok: bool| {
        if ok {
            println!("[ok]   {name}");
        } else {
            println!("[FAIL] {name}");
            failures += 1;
        }
    };

    println!("alice {VERSION} ({CODENAME}) self-check");
    let mut session = Session::new(Settings::strict());

    let filters = session.filter_stats();
    check(
        &format!(
            "filter set loaded ({} hosts, {} cosmetic, {} site rules)",
            filters.rules, filters.cosmetic, filters.site_cosmetic
        ),
        filters.rules > 90_000 && filters.cosmetic >= 10 && filters.site_cosmetic > 1_000,
    );
    let ad_host = Url::parse("https://static.doubleclick.net/instream/ad_status.js").unwrap();
    let tracker_host = Url::parse("https://www.google-analytics.com/analytics.js").unwrap();
    let ad_decision = session.intercept(&ad_host, ResourceType::Script, Some("news.example"));
    let tracker_decision =
        session.intercept(&tracker_host, ResourceType::Script, Some("news.example"));
    check("EasyList ad host refused", ad_decision.is_blocked());
    check("EasyPrivacy tracker refused", tracker_decision.is_blocked());

    let ad = Url::parse("https://securepubads.g.doubleclick.net/tag/js/gpt.js").unwrap();
    check(
        "ad host refused at script time",
        session.intercept(&ad, ResourceType::Script, Some("news.example")).is_blocked(),
    );

    let telemetry = Url::parse("https://incoming.telemetry.mozilla.org/x").unwrap();
    check(
        "telemetry refused even as a document",
        session.intercept(&telemetry, ResourceType::Document, None).is_blocked(),
    );

    let clean = Url::parse("https://cdn.example.com/app.js").unwrap();
    let clean_decision = session.intercept(&clean, ResourceType::Script, Some("news.test"));
    check("clean host allowed", !clean_decision.is_blocked());
    check(
        "cross-site referrer withheld",
        clean_decision.notes.contains(&alice_core::Note::ReferrerWithheld),
    );

    let tracked = Url::parse("http://shop.example/p?utm_source=x&gclid=y&id=9").unwrap();
    let tracked_decision = session.intercept(&tracked, ResourceType::Document, None);
    check(
        "https upgrade applied",
        tracked_decision.url.scheme == "https" && tracked_decision.url.to_string().ends_with("?id=9"),
    );
    check(
        "two tracking parameters removed",
        tracked_decision
            .notes
            .contains(&alice_core::Note::TrackersStripped(2)),
    );

    let local = Url::parse("http://localhost:8787/health").unwrap();
    check(
        "localhost never upgraded",
        session.intercept(&local, ResourceType::Document, None).url.scheme == "http",
    );

    session.set_top_level("news.example.com");
    check(
        "storage double-keyed",
        session.storage_partition("ads.tracker.test") == "example.com|tracker.test",
    );

    let cache = session.cache();
    let cached = cache.insert("internal:home", vec![1u8; 512]) && cache.get("internal:home").is_some();
    check("internal cache stores and returns", cached);
    session.wipe();
    check("wipe clears the cache", session.cache().get("internal:home").is_none());

    let bang = resolve("!gh alice");
    check(
        "bangs resolve locally",
        matches!(
            bang,
            Some(Resolution::Navigate(url))
                if url.host.as_str() == "github.com"
                    && url.request_target().contains("q=alice")
        ),
    );
    let engine = alice_core::engine("anything");
    check(
        "DuckDuckGo is the only search engine",
        alice_core::ENGINES.len() == 1
            && matches!(
                alice_core::resolve_with("quiet browser", engine),
                Some(Resolution::Search { url, .. }) if url.host.as_str() == "duckduckgo.com"
            ),
    );
    let cookie_css = session.cosmetic_css_for("www.nytimes.com");
    check(
        "site cosmetic rules follow the site",
        cookie_css.len() >= session.cosmetic_css().len() && cookie_css.contains("display:none"),
    );

    if failures == 0 {
        println!("PASS — engine and bundled data behave as specified");
        ExitCode::SUCCESS
    } else {
        println!("FAIL — {failures} check(s) failed");
        ExitCode::from(1)
    }
}

fn audit(target: &str) -> ExitCode {
    let (url, kind) = match resolve(target) {
        Some(Resolution::Navigate(url)) => (url, "navigation"),
        Some(Resolution::Search { url, .. }) => (url, "search"),
        None => {
            eprintln!("alice: cannot resolve {target:?}");
            return ExitCode::from(2);
        }
    };

    let mut session = Session::new(Settings::strict());
    session.set_top_level(&url.host);

    println!("input        {target}");
    println!("resolved     {url}");
    println!("kind         {kind}");
    println!();

    let document = session.intercept(&url, ResourceType::Document, None);
    report("document", &document);

    // Probe the request shapes a page normally issues, so the audit shows the
    // policy boundary rather than a single answer.
    for probe in [
        ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", ResourceType::Script),
        ("https://www.google-analytics.com/collect?v=1", ResourceType::Image),
        ("https://cdn.example.net/app.js", ResourceType::Script),
    ] {
        if let Some(parsed) = Url::parse(probe.0) {
            let decision = session.intercept(&parsed, probe.1, Some(&url.host));
            report(parsed.host.as_str(), &decision);
        }
    }

    let stats = session.stats();
    let filters = session.filter_stats();
    println!();
    println!(
        "filter set   {} hosts · {} cosmetic · {} site rules",
        filters.rules, filters.cosmetic, filters.site_cosmetic
    );
    println!(
        "session      {} requests · {} blocked · {} trackers removed · {} upgraded",
        stats.requests, stats.blocked, stats.trackers_removed, stats.upgraded
    );
    ExitCode::SUCCESS
}

fn report(label: &str, decision: &alice_core::Decision<'_>) {
    let verdict = if decision.is_blocked() {
        match decision.verdict {
            alice_core::Verdict::Block(reason) => match reason {
                alice_core::BlockReason::Ad => "BLOCK (ad)",
                alice_core::BlockReason::Tracker => "BLOCK (tracker)",
                alice_core::BlockReason::Telemetry => "BLOCK (telemetry)",
            },
            alice_core::Verdict::Allow => "ALLOW",
        }
    } else {
        "ALLOW"
    };
    println!("{label:<44} {verdict:<18} {}", decision.url.as_ref());
    for note in decision.notes.iter() {
        match note {
            alice_core::Note::TrackersStripped(n) => println!("{:44} removed {n} tracking parameters", ""),
            alice_core::Note::UpgradedToHttps => println!("{:44} upgraded to https", ""),
            alice_core::Note::ReferrerWithheld => println!("{:44} referrer withheld", ""),
            _ => {}
        }
    }
}
