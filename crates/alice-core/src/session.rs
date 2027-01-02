//! A browsing session: the single funnel every request passes through.
//!
//! Order of operations matters and is deliberate:
//! 1. HTTPS upgrade, before anything can observe the plaintext URL.
//! 2. Tracking-parameter removal.
//! 3. Ad/tracker/telemetry decision.
//! 4. Header shaping and referrer policy.
//!
//! The result borrows the input URL unless a rule actually rewrote it, so a
//! clean request allocates nothing.

use std::borrow::Cow;
use std::sync::OnceLock;

use crate::cache::LruCache;
use crate::filter::{BlockReason, FilterEngine, FilterStats, ResourceType, Verdict};
use crate::privacy::{self, HeaderPlan};
use crate::url::Url;

/// First-party YouTube paths that serve ad breaks, ad stats and mid-roll ad
/// info. Only subresources are blocked; a top-level navigation is left alone.
fn is_youtube_ad_request(url: &Url, resource: ResourceType) -> bool {
    if resource == ResourceType::Document {
        return false;
    }
    let host: &str = &url.host;
    let youtube = host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtubei.googleapis.com"
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com");
    if !youtube {
        return false;
    }
    let path = url.path();
    path == "/youtubei/v1/player/ad_break"
        || path == "/api/stats/ads"
        || path == "/get_midroll_info"
        || path == "/pagead"
        || path.starts_with("/pagead/")
}

/// User-facing switches. `Settings::strict()` is the shipping default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub block_ads: bool,
    pub strip_trackers: bool,
    pub https_upgrade: bool,
    pub strict_referrer: bool,
    pub ephemeral: bool,
    pub cosmetic_css: bool,
    pub cache_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self::strict()
    }
}

impl Settings {
    /// Protection on. Erase session data is opt-in, so the profile and
    /// sign-ins persist between launches unless the user turns it on.
    pub fn strict() -> Self {
        Settings {
            block_ads: true,
            strip_trackers: true,
            https_upgrade: true,
            strict_referrer: true,
            ephemeral: false,
            cosmetic_css: true,
            cache_bytes: 8 * 1024 * 1024,
        }
    }

    /// Everything off — exists for A/B measurement and bug triage, not for
    /// shipping.
    pub fn off() -> Self {
        Settings {
            block_ads: false,
            strip_trackers: false,
            https_upgrade: false,
            strict_referrer: false,
            ephemeral: false,
            cosmetic_css: false,
            cache_bytes: 1024 * 1024,
        }
    }
}

/// A policy event worth surfacing in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    UpgradedToHttps,
    TrackersStripped(usize),
    Blocked(BlockReason),
    ReferrerWithheld,
    StoragePartitioned,
}

/// Inline note list. A request produces at most a handful of notes, so keeping
/// them in the value avoids a heap allocation on the hot path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notes {
    items: [Option<Note>; 6],
    len: u8,
}

impl Default for Notes {
    fn default() -> Self {
        Notes {
            items: [None; 6],
            len: 0,
        }
    }
}

impl Notes {
    /// Empty note list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a note. Extra notes beyond the inline capacity are dropped; the
    /// verdict and URL still carry the decision.
    pub fn push(&mut self, note: Note) {
        let index = self.len as usize;
        if index < self.items.len() {
            self.items[index] = Some(note);
            self.len += 1;
        }
    }

    /// True when the note is present.
    pub fn contains(&self, note: &Note) -> bool {
        self.iter().any(|candidate| candidate == note)
    }

    /// Iterate notes in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.items[..self.len as usize].iter().flatten()
    }

    /// Number of notes held.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// True when no note was recorded.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// The result of intercepting one request. `url` is borrowed from the input
/// unless the request was upgraded or de-tracked.
#[derive(Clone, Debug)]
pub struct Decision<'a> {
    pub verdict: Verdict,
    pub url: Cow<'a, Url>,
    pub headers: HeaderPlan,
    pub notes: Notes,
}

impl Decision<'_> {
    pub fn is_blocked(&self) -> bool {
        self.verdict.is_blocked()
    }

    pub fn is_upgraded(&self) -> bool {
        self.notes.contains(&Note::UpgradedToHttps)
    }
}

/// Session counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStats {
    pub requests: u64,
    pub blocked: u64,
    pub blocked_ads: u64,
    pub blocked_trackers: u64,
    pub blocked_telemetry: u64,
    pub trackers_removed: u64,
    pub upgraded: u64,
}

/// One window, one profile, no account.
pub struct Session {
    filter: OnceLock<FilterEngine>,
    settings: Settings,
    stats: SessionStats,
    cache: LruCache,
    top_level: String,
}

impl Session {
    /// New session with the bundled filter set ready.
    pub fn new(settings: Settings) -> Self {
        let session = Self::new_lazy(settings);
        let _ = session.filter.set(FilterEngine::bundled());
        session
    }

    /// New session whose bundled filter set loads on first use. The app parses
    /// the list on a worker thread while the window and engine start, so the
    /// first request waits only if that worker has not finished yet.
    pub fn new_lazy(settings: Settings) -> Self {
        Session {
            filter: OnceLock::new(),
            settings,
            stats: SessionStats::default(),
            cache: LruCache::new(settings.cache_bytes),
            top_level: String::new(),
        }
    }

    /// New session with an explicit filter engine (tests, list updates).
    pub fn with_filter(settings: Settings, filter: FilterEngine) -> Self {
        let session = Self::new_lazy(settings);
        let _ = session.filter.set(filter);
        session
    }

    #[inline]
    fn filter(&self) -> &FilterEngine {
        self.filter.get_or_init(FilterEngine::bundled)
    }

    /// Why a host is refused for a request the engine does not see as a
    /// subresource, such as a popup target. Uses the same ad, tracker and
    /// telemetry lists; `None` when the switch is off or the host is clean.
    pub fn blocked_host(&self, host: &str) -> Option<BlockReason> {
        if !self.settings.block_ads {
            return None;
        }
        match self.filter().decide(host, ResourceType::Other) {
            Verdict::Block(reason) => Some(reason),
            Verdict::Allow => None,
        }
    }

    /// Record the site of the active top-level document.
    pub fn set_top_level(&mut self, host: &str) {
        self.top_level.clear();
        self.top_level.push_str(host);
    }

    /// Storage partition for a frame, double-keyed to the top-level site.
    pub fn storage_partition(&self, frame_host: &str) -> String {
        privacy::partition(&self.top_level, frame_host)
    }

    /// Intercept a borrowed request. `initiator` is the host of the frame that
    /// issued it; pass `None` for top-level navigations.
    pub fn intercept<'a>(
        &mut self,
        url: &'a Url,
        resource: ResourceType,
        initiator: Option<&str>,
    ) -> Decision<'a> {
        self.run(Cow::Borrowed(url), resource, initiator)
    }

    /// Verdict and header plan only, for callers that cannot rewrite the
    /// request URL (a subresource the engine already sent): the HTTPS
    /// upgrade and tracker stripping in `intercept` would allocate a copy
    /// whose rewritten form is thrown away, and neither changes the host
    /// verdict or the referrer plan. The request/blocked counters still
    /// move, exactly as in `run`.
    pub fn decide(
        &mut self,
        url: &Url,
        resource: ResourceType,
        initiator: Option<&str>,
    ) -> (Verdict, HeaderPlan) {
        self.stats.requests += 1;
        let verdict = if self.settings.block_ads {
            if is_youtube_ad_request(url, resource) {
                Verdict::Block(BlockReason::Ad)
            } else {
                self.filter().decide(&url.host, resource)
            }
        } else {
            Verdict::Allow
        };
        let cross_site = initiator
            .map(|from| privacy::is_third_party(&url.host, from))
            .unwrap_or(false);
        let headers = privacy::header_plan(cross_site && self.settings.strict_referrer);
        if let Verdict::Block(reason) = verdict {
            self.stats.blocked += 1;
            match reason {
                BlockReason::Ad => self.stats.blocked_ads += 1,
                BlockReason::Tracker => self.stats.blocked_trackers += 1,
                BlockReason::Telemetry => self.stats.blocked_telemetry += 1,
            }
        }
        (verdict, headers)
    }

    /// Header plan for a top-level document request on `host` served under
    /// `top`. Shares the referrer switch with the subresource path so both
    /// agree on what a cross-site request may carry.
    pub fn document_headers(&self, host: &str, top: &str) -> HeaderPlan {
        privacy::header_plan(self.settings.strict_referrer && privacy::is_third_party(host, top))
    }

    /// Intercept a request the caller already owns — the navigation path.
    /// Rewriting happens in place, with no copy of the original URL.
    pub fn intercept_owned(
        &mut self,
        url: Url,
        resource: ResourceType,
        initiator: Option<&str>,
    ) -> Decision<'static> {
        self.run(Cow::Owned(url), resource, initiator)
    }

    fn run<'a>(
        &mut self,
        mut target: Cow<'a, Url>,
        resource: ResourceType,
        initiator: Option<&str>,
    ) -> Decision<'a> {
        self.stats.requests += 1;
        let mut notes = Notes::new();

        if self.settings.https_upgrade && target.scheme == "http" && !target.is_local() {
            let owned = target.to_mut();
            owned.set_scheme("https");
            if owned.port == Some(80) {
                owned.port = None;
            }
            notes.push(Note::UpgradedToHttps);
            self.stats.upgraded += 1;
        }

        // Only copy the URL when there is something to strip.
        if self.settings.strip_trackers && privacy::has_tracking(&target) {
            let removed = privacy::strip_tracking(target.to_mut());
            if removed > 0 {
                notes.push(Note::TrackersStripped(removed));
                self.stats.trackers_removed += removed as u64;
            }
        }

        let verdict = if self.settings.block_ads {
            if is_youtube_ad_request(&target, resource) {
                Verdict::Block(BlockReason::Ad)
            } else {
                self.filter().decide(&target.host, resource)
            }
        } else {
            Verdict::Allow
        };

        let cross_site = initiator
            .map(|from| privacy::is_third_party(&target.host, from))
            .unwrap_or(false);
        let headers = privacy::header_plan(cross_site && self.settings.strict_referrer);

        if self.settings.strict_referrer && cross_site {
            notes.push(Note::ReferrerWithheld);
        }

        if let Verdict::Block(reason) = verdict {
            self.stats.blocked += 1;
            match reason {
                BlockReason::Ad => self.stats.blocked_ads += 1,
                BlockReason::Tracker => self.stats.blocked_trackers += 1,
                BlockReason::Telemetry => self.stats.blocked_telemetry += 1,
            }
            notes.push(Note::Blocked(reason));
        } else if !self.top_level.is_empty() {
            notes.push(Note::StoragePartitioned);
        }

        Decision {
            verdict,
            url: target,
            headers,
            notes,
        }
    }

    /// Convenience for the shell: intercept raw address-bar text.
    pub fn intercept_text(
        &mut self,
        text: &str,
        resource: ResourceType,
    ) -> Option<Decision<'static>> {
        let url = match crate::omnibox::resolve(text)? {
            crate::omnibox::Resolution::Navigate(url) => url,
            crate::omnibox::Resolution::Search { url, .. } => url,
        };
        Some(self.intercept_owned(url, resource, None))
    }

    /// Generic cosmetic stylesheet for injection after a document commits.
    pub fn cosmetic_css(&self) -> String {
        if self.settings.cosmetic_css {
            self.filter().cosmetic_css()
        } else {
            String::new()
        }
    }

    /// Cosmetic stylesheet for a page on `host`: generic rules plus the
    /// site-scoped cookie-banner and overlay rules for that site.
    pub fn cosmetic_css_for(&self, host: &str) -> String {
        if self.settings.cosmetic_css {
            self.filter().cosmetic_css_for(host)
        } else {
            String::new()
        }
    }

    /// Filter database counters.
    pub fn filter_stats(&self) -> FilterStats {
        self.filter().stats()
    }

    /// Session counters.
    pub fn stats(&self) -> SessionStats {
        self.stats
    }

    /// Cache handle for internal pages.
    pub fn cache(&mut self) -> &mut LruCache {
        &mut self.cache
    }

    /// Forget everything this session held.
    pub fn wipe(&mut self) {
        self.cache.wipe();
        self.top_level.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strict() -> Session {
        Session::new(Settings::strict())
    }

    #[test]
    fn upgrades_and_detracks_in_one_pass() {
        let mut s = strict();
        let url = Url::parse("http://news.example/story?utm_source=x&id=9").unwrap();
        let d = s.intercept(&url, ResourceType::Document, None);
        assert_eq!(d.url.to_string(), "https://news.example/story?id=9");
        assert!(d.is_upgraded());
        assert_eq!(s.stats().trackers_removed, 1);
    }

    #[test]
    fn clean_request_borrows_its_url() {
        let mut s = strict();
        let url = Url::parse("https://cdn.example.com/app.js").unwrap();
        let d = s.intercept(&url, ResourceType::Script, Some("example.com"));
        assert!(matches!(d.url, Cow::Borrowed(_)));
        assert!(!d.is_blocked());
    }

    #[test]
    fn rewritten_request_owns_its_url() {
        let mut s = strict();
        let url = Url::parse("http://news.example/?utm_source=x").unwrap();
        let d = s.intercept(&url, ResourceType::Document, None);
        assert!(matches!(d.url, Cow::Owned(_)));
    }

    #[test]
    fn blocks_network_level_ads_and_telemetry() {
        let mut s = strict();
        let page = Url::parse("https://news.example/").unwrap();
        let _ = s.intercept(&page, ResourceType::Document, None);
        s.set_top_level("news.example");

        let ad = Url::parse("https://securepubads.g.doubleclick.net/tag/js/gpt.js").unwrap();
        assert!(s
            .intercept(&ad, ResourceType::Script, Some("news.example"))
            .is_blocked());

        let telemetry = Url::parse("https://incoming.telemetry.mozilla.org/x").unwrap();
        assert!(s
            .intercept(&telemetry, ResourceType::Xhr, Some("news.example"))
            .is_blocked());
    }

    #[test]
    fn blocks_youtube_ad_endpoints_but_not_player_or_watch() {
        let mut s = strict();
        for raw in [
            "https://www.youtube.com/youtubei/v1/player/ad_break?x=1",
            "https://www.youtube.com/api/stats/ads?ad=1",
            "https://www.youtube.com/get_midroll_info?x=1",
            "https://www.youtube.com/pagead/adview?ai=1",
            "https://youtubei.googleapis.com/youtubei/v1/player/ad_break",
            "https://www.youtube-nocookie.com/pagead/x",
        ] {
            let url = Url::parse(raw).unwrap();
            assert!(
                s.intercept(&url, ResourceType::Xhr, Some("youtube.com"))
                    .is_blocked(),
                "expected ad endpoint to be blocked: {raw}"
            );
        }
        for raw in [
            "https://www.youtube.com/youtubei/v1/player?key=1",
            "https://www.youtube.com/youtubei/v1/next",
            "https://www.youtube.com/watch?v=abc",
            "https://www.youtube.com/",
            "https://notyoutube.com/api/stats/ads",
        ] {
            let url = Url::parse(raw).unwrap();
            assert!(
                !s.intercept(&url, ResourceType::Xhr, Some("youtube.com"))
                    .is_blocked(),
                "expected normal request to pass: {raw}"
            );
        }
        let document = Url::parse("https://www.youtube.com/pagead/adview?ai=1").unwrap();
        assert!(!s
            .intercept(&document, ResourceType::Document, None)
            .is_blocked());
        let mut off = Session::with_filter(Settings::off(), FilterEngine::from_text(""));
        let ad = Url::parse("https://www.youtube.com/api/stats/ads").unwrap();
        assert!(!off
            .intercept(&ad, ResourceType::Xhr, Some("youtube.com"))
            .is_blocked());
    }

    #[test]
    fn third_party_referrer_withheld() {
        let mut s = strict();
        let url = Url::parse("https://cdn.other.test/app.js").unwrap();
        let d = s.intercept(&url, ResourceType::Script, Some("news.example"));
        assert!(d.notes.contains(&Note::ReferrerWithheld));
        assert!(d.headers.remove.contains(&"referer"));
    }

    #[test]
    fn localhost_is_not_upgraded() {
        let mut s = strict();
        let url = Url::parse("http://localhost:8787/").unwrap();
        let d = s.intercept(&url, ResourceType::Document, None);
        assert_eq!(d.url.scheme, "http");
        assert!(!d.is_upgraded());
    }

    #[test]
    fn blocked_host_uses_the_lists_and_respects_the_switch() {
        let strict = strict();
        assert_eq!(
            strict.blocked_host("securepubads.g.doubleclick.net"),
            Some(BlockReason::Ad)
        );
        assert_eq!(strict.blocked_host("www.google-analytics.com"), Some(BlockReason::Tracker));
        assert_eq!(strict.blocked_host("cdn.example.com"), None);
        let off = Session::with_filter(Settings::off(), FilterEngine::bundled());
        assert_eq!(off.blocked_host("securepubads.g.doubleclick.net"), None);
    }

    #[test]
    fn decide_agrees_with_intercept_without_rewriting() {
        // The decide-only path must return the same verdict and header plan
        // as intercept for blocked, clean, cross-site, YouTube-ad and
        // tracker-laden requests.
        let cases = [
            "https://securepubads.g.doubleclick.net/x.js",
            "https://www.google-analytics.com/g.js",
            "https://cdn.example.com/app.js",
            "http://cdn.example.com/app.js?utm_source=x",
            "https://www.youtube.com/api/stats/ads",
        ];
        for case in cases {
            let url = Url::parse(case).unwrap();
            let mut a = strict();
            let via_intercept = a.intercept(&url, ResourceType::Other, Some("example.com"));
            let mut b = strict();
            let (verdict, headers) = b.decide(&url, ResourceType::Other, Some("example.com"));
            assert_eq!(verdict, via_intercept.verdict, "{case}");
            assert_eq!(headers, via_intercept.headers, "{case}");
            assert_eq!(b.stats().requests, a.stats().requests, "{case}");
            assert_eq!(b.stats().blocked, a.stats().blocked, "{case}");
        }
    }

    #[test]
    fn partitions_storage_by_top_level_site() {
        let mut s = strict();
        s.set_top_level("news.example.com");
        assert_eq!(
            s.storage_partition("ads.tracker.test"),
            "example.com|tracker.test"
        );
    }

    #[test]
    fn notes_fill_then_drop_silently() {
        let mut notes = Notes::new();
        assert!(notes.is_empty());
        for _ in 0..10 {
            notes.push(Note::UpgradedToHttps);
        }
        assert_eq!(notes.len(), 6);
        assert!(notes.contains(&Note::UpgradedToHttps));
    }

    #[test]
    fn lazy_session_loads_the_bundled_rules_on_first_use() {
        let mut s = Session::new_lazy(Settings::strict());
        let stats = s.filter_stats();
        assert!(stats.rules > 100_000, "bundled rules missing: {}", stats.rules);
        assert!(stats.site_cosmetic > 1_000);
        let url = Url::parse("https://www.google-analytics.com/collect?v=1").unwrap();
        assert!(s
            .intercept(&url, ResourceType::Image, Some("news.example"))
            .is_blocked());
    }

    #[test]
    fn stats_split_blocks_by_category() {
        let mut s = strict();
        for (raw, kind) in [
            ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", ResourceType::Script),
            ("https://www.google-analytics.com/collect?v=1", ResourceType::Image),
            ("https://incoming.telemetry.mozilla.org/x", ResourceType::Xhr),
        ] {
            let url = Url::parse(raw).unwrap();
            assert!(s.intercept(&url, kind, Some("news.example")).is_blocked());
        }
        let stats = s.stats();
        assert_eq!(stats.blocked, 3);
        assert_eq!(stats.blocked_ads, 1);
        assert_eq!(stats.blocked_trackers, 1);
        assert_eq!(stats.blocked_telemetry, 1);
    }

    #[test]
    fn section_cosmetic_rules_follow_the_top_level_site() {
        let mut s = Session::with_filter(
            Settings::strict(),
            FilterEngine::from_text("##.ad-slot\nnews.example##.cookie-wall\n"),
        );
        let css = s.cosmetic_css_for("www.news.example");
        assert!(css.contains(".cookie-wall"));
        assert!(css.contains(".ad-slot"));
        assert!(!s.cosmetic_css_for("other.example").contains(".cookie-wall"));
        s.wipe();
    }

    #[test]
    fn referrer_switch_governs_subresources_and_documents() {
        let mut strict = Settings::strict();
        strict.strict_referrer = true;
        let cross = Url::parse("https://cdn.other.test/app.js").unwrap();
        let mut on = Session::with_filter(strict, FilterEngine::from_text(""));
        assert!(on
            .intercept(&cross, ResourceType::Script, Some("news.example"))
            .headers
            .remove
            .contains(&"referer"));
        assert!(on.document_headers("other.test", "news.example").remove.contains(&"referer"));
        assert!(!on.document_headers("cdn.news.example", "news.example").remove.contains(&"referer"));

        let mut relaxed = Settings::strict();
        relaxed.strict_referrer = false;
        let mut off = Session::with_filter(relaxed, FilterEngine::from_text(""));
        let plan = off
            .intercept(&cross, ResourceType::Script, Some("news.example"))
            .headers;
        assert!(!plan.remove.contains(&"referer"));
        assert!(plan.remove.contains(&"sec-ch-ua"));
        assert!(!off.document_headers("other.test", "news.example").remove.contains(&"referer"));
        assert!(off.document_headers("other.test", "news.example").remove.contains(&"sec-ch-ua"));
        off.wipe();
        on.wipe();
    }

    #[test]
    fn off_settings_leave_requests_alone() {
        let mut s = Session::new(Settings::off());
        let url = Url::parse("http://news.example/?utm_source=x").unwrap();
        let d = s.intercept(&url, ResourceType::Document, None);
        assert_eq!(d.url.to_string(), "http://news.example/?utm_source=x");
        assert!(!d.is_blocked());
    }
}
