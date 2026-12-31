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
//!
//! Cosmetic rules come in two shapes: generic selectors (`##.ad-slot`) and
//! site-scoped selectors (`example.com##.cookie-banner`). Site-scoped rules are
//! compiled into uBlock Origin's filter lists, so cookie notices and paywall
//! overlays are hidden on the sites that ship them without touching the rest of
//! the web. Procedural selectors (uBO scriptlets) are skipped: only plain CSS
//! is injected.
//!
//! The bundled database is parsed once per process and shared by every
//! [`FilterEngine`] clone, so opening a session or flipping a protection switch
//! never re-reads the list.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::{Arc, OnceLock};

mod compact;
use compact::{Compact, BUNDLED_BLOB};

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
    /// Generic selectors applied on every page.
    pub cosmetic: usize,
    /// Site-scoped selectors applied only on matching hosts.
    pub site_cosmetic: usize,
    pub unsupported: usize,
    pub blocked: u64,
    pub allowed: u64,
}

/// FxHash-style mixer. Hostnames are 10–40 bytes, so hashing eight bytes per
/// multiply-rotate step is several times faster than a byte-at-a-time FNV pass
/// and still spreads keys evenly across the gate and rule maps.
#[derive(Clone, Copy, Default)]
pub struct FastHasher(u64);

const HASH_SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl FastHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(HASH_SEED);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().unwrap()));
        }
        let mut rest = chunks.remainder();
        if rest.len() >= 4 {
            self.add(u32::from_le_bytes(rest[..4].try_into().unwrap()) as u64);
            rest = &rest[4..];
        }
        if !rest.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(buf));
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.add(value as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ (h >> 33)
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

/// The immutable rule database. Kept behind an `Arc` so the bundled set is
/// parsed once and shared by every session and every settings toggle.
#[derive(Clone, Default)]
struct FilterData {
    /// Read-only compiled rules for the bundled list; `None` for test and
    /// update engines built from text.
    compact: Option<Compact>,
    rules: HashMap<String, Category, FastBuild>,
    /// Last two labels of every rule. A host whose two-label suffix is absent
    /// cannot match any rule, so most clean requests stop after one probe. A
    /// key with no deeper rules answers the request by itself.
    gate: HashMap<String, Gate, FastBuild>,
    exceptions: HashSet<String, FastBuild>,
    cosmetic: Vec<Box<str>>,
    /// Domain-scoped cosmetic selectors, keyed by the site that declares them.
    site_cosmetic: HashMap<String, Vec<Box<str>>, FastBuild>,
    site_rules: usize,
    unsupported: usize,
}

/// The filter database and its live counters.
pub struct FilterEngine {
    data: Arc<FilterData>,
    blocked: Cell<u64>,
    allowed: Cell<u64>,
}

impl Default for FilterEngine {
    fn default() -> Self {
        Self::bundled()
    }
}

fn new_engine(data: Arc<FilterData>) -> FilterEngine {
    FilterEngine {
        data,
        blocked: Cell::new(0),
        allowed: Cell::new(0),
    }
}

impl FilterEngine {
    /// Empty engine, ready for rules.
    pub fn empty() -> Self {
        new_engine(Arc::new(FilterData::default()))
    }

    /// The filter set shipped inside the binary. The list is parsed once per
    /// process; later calls share the same database.
    pub fn bundled() -> Self {
        static BUNDLED: OnceLock<Arc<FilterData>> = OnceLock::new();
        let data = BUNDLED.get_or_init(|| Arc::new(FilterData::bundled()));
        new_engine(Arc::clone(data))
    }

    /// Parse an EasyList-style text block.
    pub fn from_text(text: &str) -> Self {
        new_engine(Arc::new(FilterData::parse(text)))
    }

    /// Merge more rules into an existing engine (used by list updates).
    pub fn extend(&mut self, text: &str) {
        Arc::make_mut(&mut self.data).extend(text);
    }

    /// Category for a host, or `None` when it is not listed.
    #[inline]
    pub fn category_of(&self, host: &str) -> Option<Category> {
        self.data.category_of(host)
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

    /// Stylesheet that hides generic ad containers. Capped so a hostile list
    /// cannot blow up memory or the style engine.
    pub fn cosmetic_css(&self) -> String {
        self.data.cosmetic_css_for("")
    }

    /// Stylesheet for a page on `host`: generic rules plus every site-scoped
    /// rule declared for the host or one of its parent domains.
    pub fn cosmetic_css_for(&self, host: &str) -> String {
        self.data.cosmetic_css_for(host)
    }

    /// Current counters and contents.
    pub fn stats(&self) -> FilterStats {
        let compact = self.data.compact;
        FilterStats {
            rules: self.data.rules.len() + compact.map_or(0, |data| data.host_rules()),
            exceptions: self.data.exceptions.len()
                + compact.map_or(0, |data| data.exception_rules()),
            cosmetic: self.data.cosmetic.len(),
            site_cosmetic: self.data.site_rules,
            unsupported: self.data.unsupported,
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

/// Generic selectors never exceed this many entries.
const MAX_GENERIC_COSMETIC: usize = 4096;
/// Site-scoped selectors stored across all hosts.
const MAX_SITE_COSMETIC: usize = 24_000;
/// Selectors used on a single page.
const MAX_PAGE_COSMETIC: usize = 4096;
/// Longest selector accepted from a generated list.
const MAX_SELECTOR_LEN: usize = 240;
/// Stylesheet budget injected into one page.
const CSS_BUDGET: usize = 128 * 1024;

/// uBO procedural operators. They need JavaScript and are not valid CSS, so
/// they are skipped rather than injected as broken rules.
const PROCEDURAL: &[&str] = &[
    ":has-text(",
    ":upward(",
    ":xpath(",
    ":style(",
    ":remove(",
    ":remove-attr(",
    ":remove-class(",
    ":matches-css(",
    ":matches-css-before(",
    ":matches-css-after(",
    ":matches-attr(",
    ":matches-path(",
    ":matches-media(",
    ":matches-prop(",
    ":min-text-length(",
    ":watch-attr(",
    ":others(",
    ":nth-ancestor(",
    ":compiled(",
    ":spath(",
    ":shadow(",
];

impl FilterData {
    /// Build the read-only engine from the compiled blob: hash tables are
    /// zero-copy slices and only the small cosmetic lists are parsed.
    fn bundled() -> Self {
        let compact = Compact::parse(BUNDLED_BLOB);
        let mut data = FilterData {
            compact: Some(compact),
            unsupported: compact.unsupported,
            ..FilterData::default()
        };
        let mut lines = compact.cosmetic_text().lines();
        for _ in 0..compact.generic {
            if let Some(selector) = lines.next() {
                data.cosmetic.push(selector.into());
            }
        }
        // Site-scoped rules follow: one line per host, `host<TAB>selector...`.
        for line in lines {
            let Some((host, selectors)) = line.split_once('\t') else {
                continue;
            };
            let entry = data.site_cosmetic.entry(host.to_string()).or_default();
            for selector in selectors.split('\t') {
                entry.push(selector.into());
            }
        }
        data.site_rules = compact.site_rules;
        data
    }

    fn parse(text: &str) -> Self {
        let lines = text.lines().count();
        let hosts = (lines / 2).max(16);
        let mut data = FilterData {
            rules: HashMap::with_capacity_and_hasher(hosts, FastBuild),
            gate: HashMap::with_capacity_and_hasher(hosts, FastBuild),
            exceptions: HashSet::with_capacity_and_hasher(16, FastBuild),
            ..FilterData::default()
        };
        data.extend(text);
        data
    }

    fn extend(&mut self, text: &str) {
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
                if is_plain_css(selector) && self.cosmetic.len() < MAX_GENERIC_COSMETIC {
                    self.cosmetic.push(selector.into());
                } else if !selector.is_empty() {
                    self.unsupported += 1;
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
            // Site-scoped cosmetic rule: `example.com,news.test##selector`.
            if let Some((domains, selector)) = line.split_once("##") {
                self.push_site_cosmetic(domains, selector);
                continue;
            }
            let body = line.strip_prefix("||").unwrap_or(line);
            match clean_host(body) {
                Some(host) => {
                    // The first category for a host wins in the rule map. The
                    // gate must publish that same category, not the category of
                    // a later duplicate rule under another section tag.
                    let stored = match self.rules.get(&host) {
                        Some(&existing) => existing,
                        None => {
                            self.rules.insert(host.clone(), category);
                            category
                        }
                    };

                    if let Some(key) = two_label(&host) {
                        let is_root = key == host;
                        if let Some(entry) = self.gate.get_mut(key) {
                            if is_root {
                                entry.category = Some(stored);
                            } else {
                                entry.deeper = true;
                            }
                        } else {
                            let mut entry = Gate::default();
                            if is_root {
                                entry.category = Some(stored);
                            } else {
                                entry.deeper = true;
                            }
                            self.gate.insert(key.to_string(), entry);
                        }
                    }
                }
                None => self.unsupported += 1,
            }
        }
    }

    fn push_site_cosmetic(&mut self, domains: &str, raw_selector: &str) {
        let selector = raw_selector.trim();
        if !is_plain_css(selector) {
            self.unsupported += 1;
            return;
        }
        let mut hosts: [&str; 8] = [""; 8];
        let mut count = 0usize;
        for part in domains.split(',') {
            match plain_host(part) {
                Some(host) if count < hosts.len() => {
                    hosts[count] = host;
                    count += 1;
                }
                _ => {
                    self.unsupported += 1;
                    return;
                }
            }
        }
        if count == 0 {
            self.unsupported += 1;
            return;
        }
        for host in &hosts[..count] {
            if self.site_rules >= MAX_SITE_COSMETIC {
                return;
            }
            let entry = self.site_cosmetic.entry((*host).to_string()).or_default();
            if entry.len() < 512 && !entry.iter().any(|existing| &**existing == selector) {
                entry.push(selector.into());
                self.site_rules += 1;
            }
        }
    }

    #[inline]
    fn category_of(&self, host: &str) -> Option<Category> {
        if host.is_empty() {
            return None;
        }
        let dynamic = !self.rules.is_empty() || !self.exceptions.is_empty();
        if !dynamic {
            return self.compact.and_then(|compact| compact.lookup_static(host));
        }
        if !self.exceptions.is_empty() && walk(host, |c| self.exceptions.contains(c)) {
            return None;
        }
        if let Some(compact) = self.compact {
            if compact.exception_rules() != 0
                && walk(host, |candidate| compact.is_exception(candidate))
            {
                return None;
            }
        }
        let mut candidate = host;
        loop {
            // The bundled rules were loaded first, so they win on a tie with a
            // rule added later by `extend`; a deeper dynamic rule still matches
            // before a shallower bundled rule.
            if let Some(compact) = self.compact {
                if let Some(category) = compact.category(candidate) {
                    return Some(category);
                }
            }
            if let Some(&category) = self.rules.get(candidate) {
                return Some(category);
            }
            match candidate.find('.') {
                Some(i) => candidate = &candidate[i + 1..],
                None => return None,
            }
        }
    }

    fn cosmetic_css_for(&self, host: &str) -> String {
        let mut css = String::with_capacity(512);
        let mut budget = CSS_BUDGET;
        let mut count = 0usize;

        for selector in &self.cosmetic {
            if !append_selector(&mut css, selector, &mut budget, &mut count) {
                break;
            }
        }

        if host.is_empty() || self.site_cosmetic.is_empty() {
            return css;
        }
        let mut candidate = host;
        loop {
            if let Some(selectors) = self.site_cosmetic.get(candidate) {
                for selector in selectors {
                    if !append_selector(&mut css, selector, &mut budget, &mut count) {
                        return css;
                    }
                }
            }
            match candidate.find('.') {
                Some(i) => candidate = &candidate[i + 1..],
                None => return css,
            }
        }
    }
}

/// Add one selector to a page stylesheet while it fits the page caps.
fn append_selector(
    css: &mut String,
    selector: &str,
    budget: &mut usize,
    count: &mut usize,
) -> bool {
    if *count >= MAX_PAGE_COSMETIC {
        return false;
    }
    let cost = selector.len() + 23;
    if cost > *budget {
        return false;
    }
    *budget -= cost;
    *count += 1;
    css.push_str(selector);
    css.push_str("{display:none!important}\n");
    true
}

/// Plain CSS only: no scriptlets, no procedural pseudo-classes, no braces that
/// could break out of the injected rule.
fn is_plain_css(selector: &str) -> bool {
    if selector.is_empty() || selector.len() > MAX_SELECTOR_LEN {
        return false;
    }
    if selector.starts_with('+') || selector.starts_with('^') || selector.contains("-abp-") {
        return false;
    }
    if selector
        .bytes()
        .any(|b| b == b'{' || b == b'}' || b == b'\n' || b == b'\r' || b == b'\t' || b == 0)
    {
        return false;
    }
    !PROCEDURAL.iter().any(|op| selector.contains(op))
}

/// A bare lowercase hostname usable as a cosmetic-rule scope.
fn plain_host(raw: &str) -> Option<&str> {
    let host = raw.trim();
    if host.len() < 4
        || host.len() > 253
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return None;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(host)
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
    fn compiled_database_matches_the_text_source() {
        let source = include_str!("../assets/blocklist.txt");
        let text = FilterEngine::from_text(source);
        let bundled = FilterEngine::bundled();
        let a = text.stats();
        let b = bundled.stats();
        assert_eq!(a.rules, b.rules, "host rule count");
        assert_eq!(a.exceptions, b.exceptions, "exception count");
        assert_eq!(a.cosmetic, b.cosmetic, "generic cosmetic count");
        assert_eq!(a.site_cosmetic, b.site_cosmetic, "site cosmetic count");
        assert_eq!(a.unsupported, b.unsupported, "skipped rule count");
        // Every host rule and its subdomains must resolve to the same category
        // as the text parser, and clean hosts must stay allowed.
        let mut checked = 0usize;
        for raw in source.lines() {
            let line = raw.trim();
            if line.starts_with("@@||") || !line.starts_with("||") {
                continue;
            }
            let Some(host) = clean_host(line.strip_prefix("||").unwrap_or(line)) else {
                continue;
            };
            assert_eq!(
                bundled.category_of(&host),
                text.category_of(&host),
                "rule {host}"
            );
            let sub = format!("sub.{host}");
            assert_eq!(
                bundled.category_of(&sub),
                text.category_of(&sub),
                "subdomain {sub}"
            );
            checked += 1;
        }
        assert!(checked >= a.rules, "too few rules compared: {checked} < {}", a.rules);
        for host in [
            "example.com",
            "cdn.example.net",
            "news.bbc.co.uk",
            "api.github.com",
            "not-in-the-list.invalid",
            "localhost",
        ] {
            assert_eq!(bundled.category_of(host), text.category_of(host), "{host}");
        }
        // Cosmetic rules must still follow the top-level site.
        assert_eq!(
            bundled.cosmetic_css_for("www.nytimes.com").len() > bundled.cosmetic_css().len(),
            true
        );
    }

    #[test]
    fn extending_the_compiled_engine_keeps_bundled_rules() {
        let mut engine = FilterEngine::bundled();
        let before = engine.stats().rules;
        engine.extend("! [ads]\n||only-in-extended.test^\n");
        assert_eq!(engine.stats().rules, before + 1);
        assert_eq!(
            engine.category_of("only-in-extended.test"),
            Some(Category::Ads)
        );
        assert_eq!(
            engine.category_of("securepubads.g.doubleclick.net"),
            Some(Category::Ads)
        );
        assert_eq!(FilterEngine::bundled().category_of("only-in-extended.test"), None);
    }

    #[test]
    fn bundled_database_is_parsed_once_and_shared() {
        let a = FilterEngine::bundled();
        let b = FilterEngine::bundled();
        assert!(Arc::ptr_eq(&a.data, &b.data));
        // Extending one engine must not leak into the shared database.
        let mut c = FilterEngine::bundled();
        c.extend("||only-in-c.test^\n");
        assert_eq!(c.category_of("only-in-c.test"), Some(Category::Ads));
        assert_eq!(FilterEngine::bundled().category_of("only-in-c.test"), None);
    }

    #[test]
    fn cosmetic_css_is_generated() {
        let e = FilterEngine::from_text("##.ad-slot\n##[id^=banner]\n");
        let css = e.cosmetic_css();
        assert!(css.contains(".ad-slot{display:none!important}"));
        assert!(css.contains("[id^=banner]{display:none!important}"));
    }

    #[test]
    fn site_cosmetic_rules_match_the_domain_and_its_subdomains() {
        let e = FilterEngine::from_text(
            "example.com##.cookie-banner\nexample.com,news.test##.paywall\n##.ad-slot\nexample.com##.cookie-banner\n",
        );
        let s = e.stats();
        assert_eq!(s.cosmetic, 1);
        // The repeated selector for example.com is one rule, not two.
        assert_eq!(s.site_cosmetic, 3);

        let example = e.cosmetic_css_for("www.example.com");
        assert!(example.contains(".ad-slot{display:none!important}"));
        assert!(example.contains(".cookie-banner{display:none!important}"));
        assert!(example.contains(".paywall{display:none!important}"));

        let news = e.cosmetic_css_for("news.test");
        assert!(news.contains(".paywall{display:none!important}"));
        assert!(!news.contains(".cookie-banner"));

        let other = e.cosmetic_css_for("unrelated.test");
        assert!(other.contains(".ad-slot"));
        assert!(!other.contains(".paywall"));
        assert!(e.cosmetic_css_for("").contains(".ad-slot"));
    }

    #[test]
    fn procedural_and_unsafe_cosmetic_rules_are_skipped() {
        let e = FilterEngine::from_text(
            "example.com##.banner:has-text(Subscribe)\nexample.com##+js(nowebrtc)\nexample.com##.x:style(color:red)\nexample.com##.ok\nexample.com##}body{display:none\nexample.com##.ok2\nexample.com##.tab\there\n",
        );
        let css = e.cosmetic_css_for("example.com");
        assert!(css.contains(".ok{display:none!important}"));
        let s = e.stats();
        // `.ok2` sorts into the site map too; unsafe rules are counted and dropped.
        assert!(css.contains(".ok2"));
        assert_eq!(s.site_cosmetic, 2);
        assert_eq!(s.unsupported, 5);
    }

    #[test]
    fn hasher_spreads_short_hosts() {
        fn hash(text: &str) -> u64 {
            let mut h = FastHasher::default();
            h.write(text.as_bytes());
            h.write_u8(0xff);
            h.finish()
        }
        assert_ne!(hash("example.com"), hash("example.org"));
        assert_ne!(hash("a.example.com"), hash("b.example.com"));
        assert_ne!(hash(""), hash("a"));
        // Hash is deterministic across calls.
        assert_eq!(hash("doubleclick.net"), hash("doubleclick.net"));
    }
}
