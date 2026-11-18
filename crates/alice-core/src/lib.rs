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
pub use omnibox::{resolve, Resolution, SearchEngine, DUCKDUCKGO};
pub use privacy::{header_plan, is_third_party, site_key, strip_tracking, HeaderPlan};
pub use session::{Decision, Note, Notes, Session, SessionStats, Settings};
pub use url::{Text, Url};

/// Engine version, taken from the crate manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Release codename. Shown in the chrome and in `alice --version`.
pub const CODENAME: &str = "Aurora";
