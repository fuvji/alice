//! End-to-end policy tests against the public engine API.

use alice_core::{
    engine, resolve, resolve_with, FilterEngine, Note, Resolution, ResourceType, Session,
    Settings, Url, Verdict, DUCKDUCKGO,
};

fn session() -> Session {
    Session::new(Settings::strict())
}

#[test]
fn loading_a_realistic_page_blocks_the_pixels() {
    let mut s = session();
    s.set_top_level("news.example");

    let page = Url::parse("https://news.example/world/story?id=7").unwrap();
    assert_eq!(
        s.intercept(&page, ResourceType::Document, None).verdict,
        Verdict::Allow
    );

    let requests = [
        ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", ResourceType::Script),
        ("https://www.google-analytics.com/collect?v=1", ResourceType::Image),
        ("https://connect.facebook.net/en_US/fbevents.js", ResourceType::Script),
        ("https://cdn.news.example/app.js", ResourceType::Script),
        ("https://fonts.news.example/inter.woff2", ResourceType::Font),
    ];

    let mut blocked = 0;
    for (raw, kind) in requests {
        let url = Url::parse(raw).unwrap();
        if s.intercept(&url, kind, Some("news.example")).is_blocked() {
            blocked += 1;
        }
    }

    assert_eq!(blocked, 3, "ad, analytics and pixel must be refused");
    assert_eq!(s.stats().blocked, 3);
    assert_eq!(s.stats().requests, 6);
}

#[test]
fn clicking_a_tracked_link_lands_clean() {
    let mut s = session();
    let url = Url::parse(
        "http://shop.example/checkout?id=9&utm_source=newsletter&gclid=Af9&mc_eid=88",
    )
    .unwrap();
    let decision = s.intercept(&url, ResourceType::Document, None);

    assert_eq!(
        decision.url.to_string(),
        "https://shop.example/checkout?id=9"
    );
    assert!(decision.notes.contains(&Note::TrackersStripped(3)));
    assert!(decision.notes.contains(&Note::UpgradedToHttps));
    assert_eq!(s.stats().trackers_removed, 3);
}

#[test]
fn exceptions_survive_a_custom_list() {
    let filter = FilterEngine::from_text("||tracker.test^\n@@||allowed.tracker.test^\n");
    let mut s = Session::with_filter(Settings::strict(), filter);

    let allowed = Url::parse("https://allowed.tracker.test/a.js").unwrap();
    let blocked = Url::parse("https://x.tracker.test/a.js").unwrap();

    assert!(!s.intercept(&allowed, ResourceType::Script, None).is_blocked());
    assert!(s.intercept(&blocked, ResourceType::Script, None).is_blocked());
}

#[test]
fn omnibox_feeds_the_engine() {
    let mut s = session();
    let decision = s.intercept_text("news.example", ResourceType::Document).unwrap();
    assert_eq!(decision.url.to_string(), "https://news.example/");

    match resolve("privacy browser").unwrap() {
        Resolution::Search { url, .. } => {
            let d = s.intercept(&url, ResourceType::Document, None);
            assert_eq!(d.url.host, "duckduckgo.com");
        }
        other => panic!("expected search, got {other:?}"),
    }
}

#[test]
fn duckduckgo_is_the_only_engine_and_bangs_reach_the_right_host() {
    let mut s = session();
    let ddg = resolve_with("quiet browser", &DUCKDUCKGO).unwrap();
    let Resolution::Search { url, .. } = ddg else {
        panic!("expected search");
    };
    let decision = s.intercept(&url, ResourceType::Document, None);
    assert_eq!(decision.url.host, "duckduckgo.com");
    assert_eq!(
        decision.url.request_target(),
        "/?q=quiet+browser"
    );

    let bang = resolve("!gh alice").unwrap();
    let Resolution::Navigate(url) = bang else {
        panic!("expected navigation");
    };
    assert_eq!(url.host, "github.com");
    assert_eq!(url.request_target(), "/search?q=alice&type=repositories");

    assert_eq!(engine("brave").key, "ddg");
    assert_eq!(alice_core::ENGINES.len(), 1);
}

#[test]
fn bundled_cosmetic_rules_hide_cookie_notices_by_site() {
    let filter = FilterEngine::bundled();
    let stats = filter.stats();
    assert!(
        stats.site_cosmetic > 500,
        "site cosmetic rules: {}",
        stats.site_cosmetic
    );
    let s = Session::with_filter(Settings::strict(), FilterEngine::bundled());
    // Built-in generic rules are always present.
    assert!(s.cosmetic_css().contains("display:none"));
    assert!(s.cosmetic_css_for("example.com").contains("display:none"));
    // Unknown hosts do not receive the whole site database.
    let unknown = s.cosmetic_css_for("unlisted.invalid");
    assert!(unknown.len() < 8 * 1024, "unexpected css: {} bytes", unknown.len());
}

#[test]
fn cache_is_bounded_and_wipable() {
    let mut s = Session::new(Settings::strict());
    let cache = s.cache();
    assert!(cache.insert("home", vec![7; 1024]));
    assert_eq!(cache.get("home").map(|b| b.len()), Some(1024));
    assert!(cache.stats().bytes <= cache.stats().budget);
    s.wipe();
    assert!(s.cache().get("home").is_none());
}

#[test]
fn strict_settings_are_the_default() {
    assert_eq!(Settings::default(), Settings::strict());
    assert!(!Settings::strict().ephemeral);
    let s = session();
    assert!(s.cosmetic_css().contains("display:none"));
    assert!(s.filter_stats().rules > 100);
}

/// Deterministic xorshift so the fuzz loops are reproducible in CI.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() as usize) % items.len()]
    }
}

#[test]
fn fuzz_url_parser_never_panics_and_round_trips() {
    const PIECES: &[&str] = &[
        "http://", "https://", "alice:", "about:", "file:///", "localhost:80", "a.b", "example.com",
        "/p", "?q=1", "&utm_source=x", "#frag", "@user", ":8080", "[::1]", "..", "%20", "é", " ",
        "\t", "\\", "|", "<", ">", "\"", "127.0.0.1", "?", "&&", "=", "/", ".", "-", "_", "0",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..20_000 {
        let count = (rng.next() % 7) as usize + 1;
        let mut input = String::new();
        for _ in 0..count {
            input.push_str(rng.pick(PIECES));
        }
        let Some(url) = Url::parse(&input) else {
            continue;
        };
        // A parsed URL must print and re-parse to the same value.
        let printed = url.to_string();
        let reparsed = Url::parse(&printed).expect("serialized URL must parse");
        assert_eq!(url, reparsed, "round trip failed for {input:?}");

        // Hierarchical URLs always carry a rooted target; no target holds whitespace.
        if !url.host.is_empty() {
            assert!(url.request_target().starts_with('/'), "target for {input:?}");
        }
        assert!(!url.request_target().contains(char::is_whitespace));
        // The funnel must accept any parsed URL without panicking.
        let mut s = Session::new(Settings::strict());
        let _ = s.intercept(&url, ResourceType::Document, Some("initiator.test"));
        let _ = resolve(&input);
    }
}

#[test]
fn fuzz_filter_parser_never_panics() {
    const RULES: &[&str] = &[
        "! [ads]", "! [trackers]", "! [telemetry]", "##.ad-slot", "||doubleclick.net^",
        "||a.b.c.test^", "@@||good.test^", "||ads.test^$third-party", "||*.bad^",
        "example.com##.cookie", "example.com,news.test##.wall:has-text(x)", "||site.test/path/*",
        "0.0.0.0 hosts.test", "##+js(x)", "example.com##}body{", "||UPPER.test^", "||x.test:8080^",
        "||", "@@||", "##", "! comment", "[Adblock]", "||tracker.test^",
    ];
    const HOSTS: &[&str] = &[
        "doubleclick.net", "a.doubleclick.net", "b.a.b.c.test", "good.test", "bad.good.test",
        ".", "..", "", "x", "ads.test", "news.test", "example.com", "UPPER.test", "x.test",
        "cdn.example.org", "-._", "a.b.c.d.e.f",
    ];
    let mut rng = Rng(0x1234_5678_9abc_def0);
    for _ in 0..600 {
        let mut text = String::new();
        for _ in 0..(rng.next() % 12 + 1) {
            text.push_str(rng.pick(RULES));
            text.push('\n');
        }
        let engine = FilterEngine::from_text(&text);
        for _ in 0..12 {
            let host = *rng.pick(HOSTS);
            let category = engine.category_of(host);
            assert_eq!(category, engine.category_of(host));
            let _ = engine.decide(host, ResourceType::Script);
            let _ = engine.decide(host, ResourceType::Document);
            let css = engine.cosmetic_css_for(host);
            assert!(css.len() <= 128 * 1024 + 64);
        }
        let stats = engine.stats();
        assert!(stats.rules < 1000);
        assert!(stats.site_cosmetic < 1000);
    }
}
