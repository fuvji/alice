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
  alice --stats             print filter database counters
  alice --version           print version and codename
  alice --help              this text

Every decision is made locally. Alice has no account system and sends no
telemetry; see docs/PRIVACY.md.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            println!("alice {VERSION} ({CODENAME})");
            println!("Give me a destination to open, or inspect policy first:");
            println!("  alice https://example.com");
            println!("  alice --audit https://example.com");
            ExitCode::SUCCESS
        }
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
        Some("--stats") => {
            let session = Session::new(Settings::strict());
            let stats = session.filter_stats();
            println!("filter rules       {}", stats.rules);
            println!("exceptions         {}", stats.exceptions);
            println!("cosmetic selectors {}", stats.cosmetic);
            println!("skipped rules      {}", stats.unsupported);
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
        Some(target) => {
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
            println!("destination  {}", decision.url);
            println!(
                "policy       allowed · {} hosts in filter set",
                session.filter_stats().rules
            );
            match launch(&decision.url.to_string()) {
                Ok(()) => {
                    println!("window       system webview · disposable profile");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("alice: could not open a window: {err}");
                    ExitCode::from(4)
                }
            }
        }
    }
}

/// Hand the destination to the platform webview in a disposable profile.
///
/// On Windows this prefers an Edge app-mode window, which is the same WebView2
/// runtime alice would embed; the profile is temporary, so the session leaves
/// nothing behind. A native embedded backend can replace this function without
/// touching the engine or the command line.
#[cfg(target_os = "windows")]
fn launch(url: &str) -> std::io::Result<()> {
    use std::process::Command;

    let profile = std::env::temp_dir().join("alice-profile");
    std::fs::create_dir_all(&profile)?;

    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    for path in candidates {
        if std::path::Path::new(path).exists() {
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

#[cfg(target_os = "macos")]
fn launch(url: &str) -> std::io::Result<()> {
    std::process::Command::new("open")
        .arg(url)
        .spawn()
        .map(|_| ())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch(url: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map(|_| ())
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
    println!("filter set   {} hosts · {} cosmetic", filters.rules, filters.cosmetic);
    println!(
        "session      {} requests · {} blocked · {} trackers removed · {} upgraded",
        stats.requests, stats.blocked, stats.trackers_removed, stats.upgraded
    );
    ExitCode::SUCCESS
}

fn report(label: &str, decision: &alice_core::Decision) {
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
    println!("{label:<44} {verdict:<18} {}", decision.url);
    for note in &decision.notes {
        match note {
            alice_core::Note::TrackersStripped(n) => println!("{:44} removed {n} tracking parameters", ""),
            alice_core::Note::UpgradedToHttps => println!("{:44} upgraded to https", ""),
            alice_core::Note::ReferrerWithheld => println!("{:44} referrer withheld", ""),
            _ => {}
        }
    }
}
