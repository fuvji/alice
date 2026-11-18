//! End-to-end policy tests against the public engine API.

use alice_core::{
    resolve, FilterEngine, Note, Resolution, ResourceType, Session, Settings, Url, Verdict,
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
    let s = session();
    assert!(s.cosmetic_css().contains("display:none"));
    assert!(s.filter_stats().rules > 100);
}
