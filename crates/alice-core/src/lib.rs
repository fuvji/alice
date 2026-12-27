//! # alice-core
//!
//! The decision layer of the Alice browser. Every request the shell is about to
//! make passes through here first, where it is upgraded, de-tracked, filtered
//! and finally allowed or refused.
//!
//! The crate is deliberately dependency-free: it builds with nothing but the
//! Rust standard library, so it can be audited, fuzzed and benchmarked in
//! isolation from the windowing and webview crates.
//!
//! ```
//! use alice_core::{ResourceType, Session, Settings, Url};
//!
//! let mut session = Session::new(Settings::strict());
//! let url = Url::parse("http://doubleclick.net/pixel?utm_source=x").unwrap();
//! let decision = session.intercept(&url, ResourceType::Image, Some("https://news.example"));
//! assert!(decision.is_blocked());
//! ```

pub mod cache;
pub mod filter;
pub mod omnibox;
pub mod privacy;
pub mod session;
pub mod url;

pub use cache::LruCache;
pub use filter::{BlockReason, Category, FilterEngine, ResourceType, Verdict};
pub use omnibox::{
    engine, resolve, resolve_with, Resolution, SearchEngine, BANGS, DUCKDUCKGO, ENGINES,
};
pub use privacy::{header_plan, is_third_party, site_key, strip_tracking, HeaderPlan};
pub use session::{Decision, Note, Notes, Session, SessionStats, Settings};
pub use url::{Text, Url};


/// Engine version, taken from the crate manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Release codename. Shown in the chrome and in `alice --version`.
pub const CODENAME: &str = "Aurora";

/// The one public origin the app and launcher use.
///
/// Edit `origin.txt` at the repository root and rebuild; nothing else in the
/// code hardcodes a host. The deployed site derives its own displayed host
/// from the browser, so it follows a custom domain automatically.
pub fn site_origin() -> &'static str {
    include_str!("../../../origin.txt").trim()
}

/// Raw bundled filter text for engines that block with a WebKit content
/// blocker rule list instead of the per-request host lookup (Linux and macOS).
/// The compact hashed table cannot rebuild host names, so those targets carry
/// the rule text once and turn it into rule lists at start-up.
#[cfg(any(not(windows), test))]
pub fn blocker_source() -> &'static str {
    include_str!("../assets/blocklist.txt")
}

#[cfg(test)]
mod tests {
    #[test]
    fn site_origin_is_a_bare_https_origin() {
        let origin = super::site_origin();
        assert!(origin.starts_with("https://"));
        assert!(!origin.ends_with('/'));
        assert!(!origin.chars().any(char::is_whitespace));
    }

    #[cfg(any(not(windows), test))]
    #[test]
    fn blocker_source_lists_the_bundled_hosts() {
        let source = super::blocker_source();
        let hosts = source
            .lines()
            .filter(|line| {
                let line = line.trim();
                line.starts_with("||") && line.ends_with('^')
            })
            .count();
        assert!(hosts > 100_000, "only {hosts} host rules in the filter source");
    }
}
