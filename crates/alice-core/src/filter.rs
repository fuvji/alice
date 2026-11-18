//! Ad, tracker and telemetry filtering.
//!
//! Rules are host-anchored (`||host^`), stored once in a single flat map with a
//! fast non-cryptographic hasher, and matched by walking host suffixes. A click
//! through `a.b.example.com` probes `a.b.example.com`, `b.example.com` and
//! `example.com` — no regex, no per-request allocation.
//!
//! `@@||` exceptions always win. Document requests are allowed through so a
//! user who types an ad domain intentionally still lands on the page; telemetry
//! endpoints are blocked at every resource type.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};

/// Why a host is on a list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Ads = 0,
    Trackers = 1,
    Telemetry = 2,
}

/// The kind of request being made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResourceType {
    Document,
    Script,
    Image,
    Stylesheet,
    Font,
    Xhr,
    Media,
    Other,
}

/// A refusal, carrying the list that produced it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockReason {
    Ad,
    Tracker,
    Telemetry,
}

impl From<Category> for BlockReason {
    fn from(c: Category) -> Self {
        match c {
            Category::Ads => BlockReason::Ad,
            Category::Trackers => BlockReason::Tracker,
            Category::Telemetry => BlockReason::Telemetry,
        }
    }
}

/// The engine's answer for a single request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Allow,
    Block(BlockReason),
}

impl Verdict {
    pub fn is_blocked(self) -> bool {
        matches!(self, Verdict::Block(_))
    }
}

/// Snapshot of engine contents and counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterStats {
    pub rules: usize,
    pub exceptions: usize,
    pub cosmetic: usize,
    pub unsupported: usize,
    pub blocked: u64,
    pub allowed: u64,
}

/// FNV-1a. Short keys, one pass, no SIMD dependency — faster than SipHash for
/// the 20–40 byte hostnames this map holds.
#[derive(Clone, Copy, Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Build hasher for [`FastHasher`].
#[derive(Clone, Copy, Default)]
pub struct FastBuild;

impl BuildHasher for FastBuild {
    type Hasher = FastHasher;
    fn build_hasher(&self) -> FastHasher {
        FastHasher(0)
    }
}

/// The filter database and its live counters.
pub struct FilterEngine {
    rules: HashMap<String, Category, FastBuild>,
    /// Last two labels of every rule. A host whose two-label suffix is absent
    /// cannot match any rule, so most clean requests stop after one probe. A
    /// key with no deeper rules answers the request by itself.
    gate: HashMap<String, Gate, FastBuild>,
    exceptions: HashSet<String, FastBuild>,
    cosmetic: Vec<Box<str>>,
    unsupported: usize,
    blocked: Cell<u64>,
    allowed: Cell<u64>,
}

impl Default for FilterEngine {
    fn default() -> Self {
        Self::bundled()
    }
}

impl FilterEngine {
    /// Empty engine, ready for rules.
    pub fn empty() -> Self {
        FilterEngine {
            rules: HashMap::with_hasher(FastBuild),
            gate: HashMap::with_hasher(FastBuild),
            exceptions: HashSet::with_hasher(FastBuild),
            cosmetic: Vec::new(),
            unsupported: 0,
            blocked: Cell::new(0),
            allowed: Cell::new(0),
        }
    }

    /// The filter set shipped inside the binary.
    pub fn bundled() -> Self {
        Self::from_text(include_str!("../assets/blocklist.txt"))
    }

    /// Parse an EasyList-style text block.
    pub fn from_text(text: &str) -> Self {
        let mut engine = Self::empty();
        engine.extend(text);
        engine
    }

    /// Merge more rules into an existing engine (used by signed list updates).
    pub fn extend(&mut self, text: &str) {
        let mut category = Category::Ads;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('!') {
                let lower = line.to_ascii_lowercase();
                if lower.contains("[trackers]") {
                    category = Category::Trackers;
                } else if lower.contains("[telemetry]") {
                    category = Category::Telemetry;
                } else if lower.contains("[ads]") {
                    category = Category::Ads;
                }
                continue;
            }
            if line.starts_with('[') {
                continue;
            }
            if let Some(selector) = line.strip_prefix("##") {
                let selector = selector.trim();
                if !selector.is_empty() && self.cosmetic.len() < 4096 {
                    self.cosmetic.push(selector.into());
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("@@||") {
                match clean_host(rest) {
                    Some(host) => {
                        self.exceptions.insert(host);
                    }
                    None => self.unsupported += 1,
                }
                continue;
            }
            let body = line.strip_prefix("||").unwrap_or(line);
            match clean_host(body) {
                Some(host) => {
                    let key = two_label(&host).map(str::to_owned);
                    let is_root = key.as_deref() == Some(host.as_str());

                    // The first category for a host wins in the rule map. The
                    // gate must publish that same category, not the category of
                    // a later duplicate rule under another section tag.
                    let stored = *self.rules.entry(host).or_insert(category);

                    if let Some(key) = key {
                        let entry = self.gate.entry(key).or_default();
                        if is_root {
                            entry.category = Some(stored);
                        } else {
                            entry.deeper = true;
                        }
                    }
                }
                None => self.unsupported += 1,
            }
        }
    }

    /// Category for a host, or `None` when it is not listed.
    #[inline]
    pub fn category_of(&self, host: &str) -> Option<Category> {
        if host.is_empty() {
            return None;
        }
        if !self.exceptions.is_empty() && walk(host, |c| self.exceptions.contains(c)) {
            return None;
        }

        // One probe rejects clean hosts, and answers hosts whose two-label key
        // is the only rule underneath it.
        let key = two_label(host)?;
        match self.gate.get(key) {
            Some(gate) if !gate.deeper => return gate.category,
            Some(_) => {}
            None => return None,
        }

        let mut candidate = host;
        loop {
            if let Some(&category) = self.rules.get(candidate) {
                return Some(category);
            }
            match candidate.find('.') {
                Some(i) => candidate = &candidate[i + 1..],
                None => return None,
            }
        }
    }

    /// Decide a request. Counters are cheap single-threaded cells; the shell
    /// owns one engine per window.
    pub fn decide(&self, host: &str, resource: ResourceType) -> Verdict {
        let Some(category) = self.category_of(host) else {
            self.allowed.set(self.allowed.get() + 1);
            return Verdict::Allow;
        };

        // A top-level navigation is an explicit act by the user. Telemetry is
        // still refused: nothing legitimate lives there.
        if resource == ResourceType::Document && category != Category::Telemetry {
            self.allowed.set(self.allowed.get() + 1);
            return Verdict::Allow;
        }

        self.blocked.set(self.blocked.get() + 1);
        Verdict::Block(category.into())
    }

    /// Stylesheet that hides matching ad containers. Capped so a hostile list
    /// cannot blow up memory or the style engine.
    pub fn cosmetic_css(&self) -> String {
        let mut css = String::with_capacity(self.cosmetic.len() * 32);
        let mut budget = 64 * 1024;
        for selector in &self.cosmetic {
            let cost = selector.len() + 22;
            if cost > budget {
                break;
            }
            budget -= cost;
            css.push_str(selector);
            css.push_str("{display:none!important}\n");
        }
        css
    }

    /// Current counters and contents.
    pub fn stats(&self) -> FilterStats {
        FilterStats {
            rules: self.rules.len(),
            exceptions: self.exceptions.len(),
            cosmetic: self.cosmetic.len(),
            unsupported: self.unsupported,
            blocked: self.blocked.get(),
            allowed: self.allowed.get(),
        }
    }
}

/// What lives under a two-label key.
#[derive(Clone, Copy, Default)]
struct Gate {
    category: Option<Category>,
    deeper: bool,
}

/// Last two labels of a host, which is the shortest suffix every rule key can
/// share with a matching host. `None` for single-label hosts.
#[inline]
fn two_label(host: &str) -> Option<&str> {
    let last = host.rfind('.')?;
    match host[..last].rfind('.') {
        Some(prev) => Some(&host[prev + 1..]),
        None => Some(host),
    }
}

fn walk(host: &str, mut predicate: impl FnMut(&str) -> bool) -> bool {
    let mut candidate = host;
    loop {
        if predicate(candidate) {
            return true;
        }
        match candidate.find('.') {
            Some(i) => candidate = &candidate[i + 1..],
            None => return false,
        }
    }
}

/// Normalise a rule body into a bare lowercase host. Returns `None` for
/// wildcards and path rules, which this engine deliberately does not guess at.
fn clean_host(raw: &str) -> Option<String> {
    let mut s = raw.trim();

    for prefix in ["0.0.0.0 ", "127.0.0.1 ", "::1 "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
        }
    }

    if let Some(i) = s.find('$') {
        s = &s[..i];
    }
    s = s.trim_end_matches('^');
    s = s.trim_end_matches('|');
    s = s.trim_end_matches('.');

    // Path-scoped rules are not representable as host rules. Skipping is
    // honest; widening `example.com/path` to all of `example.com` is not.
    if s.contains('/') {
        return None;
    }

    let host = s.to_ascii_lowercase();
    if host.len() < 4
        || !host.contains('.')
        || host.contains('*')
        || host.contains('?')
        || host.contains(' ')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
! Title: test
! [ads]
||ads.example^
||doubleclick.net^$third-party
! [trackers]
||tracker.test^
@@||good.tracker.test^
! [telemetry]
||metrics.vendor.test^
##.ad-slot
";

    #[test]
    fn parses_and_categorises_rules() {
        let e = FilterEngine::from_text(LIST);
        let s = e.stats();
        assert_eq!(s.rules, 4);
        assert_eq!(s.exceptions, 1);
        assert_eq!(s.cosmetic, 1);
        assert_eq!(e.category_of("ads.example"), Some(Category::Ads));
        assert_eq!(e.category_of("dclick.doubleclick.net"), Some(Category::Ads));
        assert_eq!(e.category_of("cdn.tracker.test"), Some(Category::Trackers));
        assert_eq!(
            e.category_of("eu.metrics.vendor.test"),
            Some(Category::Telemetry)
        );
        assert_eq!(e.category_of("example.com"), None);
    }

    #[test]
    fn exception_wins_over_suffix_rule() {
        let e = FilterEngine::from_text(LIST);
        assert_eq!(e.category_of("good.tracker.test"), None);
        assert_eq!(e.category_of("bad.tracker.test"), Some(Category::Trackers));
    }

    #[test]
    fn documents_pass_ads_but_never_telemetry() {
        let e = FilterEngine::from_text(LIST);
        assert_eq!(e.decide("ads.example", ResourceType::Document), Verdict::Allow);
        assert!(e.decide("ads.example", ResourceType::Script).is_blocked());
        assert!(e.decide("metrics.vendor.test", ResourceType::Document).is_blocked());
    }

    #[test]
    fn gate_keeps_deep_rules_matching() {
        let e = FilterEngine::from_text("||a.b.c.test^\n");
        assert_eq!(e.category_of("x.a.b.c.test"), Some(Category::Ads));
        assert_eq!(e.category_of("b.c.test"), None);
        assert_eq!(e.category_of("cdn.example.com"), None);
    }

    #[test]
    fn gate_category_matches_rule_map_for_duplicates() {
        let e = FilterEngine::from_text(
            "! [ads]\n||example.test^\n! [trackers]\n||example.test^\n||deep.example.test^\n",
        );
        // First rule wins in the map, and the gate must agree for the root and
        // for every host that resolves through that root.
        assert_eq!(e.category_of("example.test"), Some(Category::Ads));
        assert_eq!(e.category_of("other.example.test"), Some(Category::Ads));
        assert_eq!(e.category_of("deep.example.test"), Some(Category::Trackers));
    }

    #[test]
    fn gate_answers_shallow_rules_directly() {
        let e = FilterEngine::from_text("||ads.test^\n||deep.ads.test^\n||only.test^\n");
        // `ads.test` has a deeper rule, so the walk must still run.
        assert_eq!(e.category_of("x.ads.test"), Some(Category::Ads));
        assert_eq!(e.category_of("deep.ads.test"), Some(Category::Ads));
        // `only.test` is the whole subtree.
        assert_eq!(e.category_of("a.b.only.test"), Some(Category::Ads));
        assert_eq!(e.category_of("unlisted.test"), None);
    }

    #[test]
    fn ignores_wildcards_and_paths() {
        let e = FilterEngine::from_text("||*.ads.test^\n||site.test/banner/*\n.example.test\n");
        assert_eq!(e.stats().rules, 1);
        assert_eq!(e.stats().unsupported, 2);
    }

    #[test]
    fn bundled_set_has_rules() {
        let e = FilterEngine::bundled();
        let s = e.stats();
        assert!(s.rules > 100, "bundled rules: {}", s.rules);
        assert!(s.cosmetic > 0);
        assert_eq!(
            e.category_of("securepubads.g.doubleclick.net"),
            Some(Category::Ads)
        );
        assert_eq!(
            e.category_of("www.google-analytics.com"),
            Some(Category::Trackers)
        );
    }

    #[test]
    fn cosmetic_css_is_generated() {
        let e = FilterEngine::from_text("##.ad-slot\n##[id^=banner]\n");
        let css = e.cosmetic_css();
        assert!(css.contains(".ad-slot{display:none!important}"));
        assert!(css.contains("[id^=banner]{display:none!important}"));
    }
}
