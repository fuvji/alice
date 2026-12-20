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
    engine, next_engine, resolve, resolve_with, Resolution, SearchEngine, BANGS, BING, BRAVE,
    DUCKDUCKGO, ENGINES, GOOGLE, STARTPAGE,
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

#[cfg(test)]
mod tests {
    #[test]
    fn site_origin_is_a_bare_https_origin() {
        let origin = super::site_origin();
        assert!(origin.starts_with("https://"));
        assert!(!origin.ends_with('/'));
        assert!(!origin.chars().any(char::is_whitespace));
    }
}
