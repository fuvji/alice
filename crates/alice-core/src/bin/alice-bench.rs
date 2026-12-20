//! Repeatable micro-benchmarks for the engine hot paths.
//!
//! Run with `cargo run --release -p alice-core --bin alice-bench`.
//! Every number printed is measured on the host that runs it; nothing here is
//! an estimate, a target, or a vendor claim. One operation per timed iteration.

use std::hint::black_box;
use std::time::Instant;

use alice_core::{
    header_plan, resolve, FilterEngine, LruCache, ResourceType, Session, Settings, Url,
};

fn bench<F: FnMut()>(name: &str, iters: u64, mut f: F) -> f64 {
    // Warm the branch predictor and the caches before the timed loop.
    for _ in 0..iters / 10 {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let ns = start.elapsed().as_nanos() as f64 / iters as f64;
    println!(
        "{:<40} {:>10.1} ns/op {:>12.2} Mops/s",
        name,
        ns,
        1000.0 / ns
    );
    ns
}

fn main() {
    println!("alice-core {} — engine micro-benchmarks", alice_core::VERSION);
    println!("host: {} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!();

    // Time the one-time parse that every later session shares.
    let parse_start = Instant::now();
    let filter = FilterEngine::bundled();
    let parse_ms = parse_start.elapsed().as_secs_f64() * 1000.0;
    let stats = filter.stats();
    println!(
        "filter set: {} hosts, {} exceptions, {} generic cosmetic, {} site cosmetic rules",
        stats.rules, stats.exceptions, stats.cosmetic, stats.site_cosmetic
    );
    println!("bundled parse (once per process): {:.2} ms", parse_ms);
    println!();

    bench("session::new (shared filter set)", 200_000, || {
        black_box(Session::new(black_box(Settings::strict())));
    });

    bench("url parse", 2_000_000, || {
        black_box(
            Url::parse(black_box(
                "https://news.example.com/world/2026/story?utm_source=home&id=91",
            ))
            .is_some(),
        );
    });

    bench("filter decision: blocked host", 2_000_000, || {
        black_box(filter.decide(
            black_box("securepubads.g.doubleclick.net"),
            ResourceType::Script,
        ));
    });

    bench("filter decision: clean host", 2_000_000, || {
        black_box(filter.decide(black_box("cdn.example.com"), ResourceType::Image));
    });

    bench("filter decision: deep listed host", 2_000_000, || {
        black_box(filter.decide(black_box("pagead2.googlesyndication.com"), ResourceType::Xhr));
    });

    bench("header plan (cross-site)", 2_000_000, || {
        black_box(header_plan(black_box(true)));
    });

    // Intercept runs before the allocation-heavy omnibox rows so heap churn
    // from another benchmark cannot flatter or penalise it.
    let mut session = Session::new(Settings::strict());
    let tracked = Url::parse(
        "https://shop.example/item?utm_source=mail&utm_campaign=q4&fbclid=abc&id=42",
    )
    .unwrap();
    bench("intercept: upgrade + strip + decide", 1_000_000, || {
        black_box(session.intercept(black_box(&tracked), ResourceType::Document, None));
    });

    let plain = Url::parse("https://cdn.example.com/app.js").unwrap();
    bench("intercept: clean request", 1_000_000, || {
        black_box(session.intercept(
            black_box(&plain),
            ResourceType::Script,
            Some("example.com"),
        ));
    });

    let mut cache = LruCache::new(8 * 1024 * 1024);
    cache.insert("home", vec![7u8; 2048]);
    bench("cache get (hit, 2 KiB entry)", 2_000_000, || {
        black_box(cache.get(black_box("home")).map(|value| value.len()));
    });

    bench("cache insert (2 KiB, hot)", 200_000, || {
        black_box(cache.insert(black_box("home"), vec![7u8; 2048]));
    });

    bench("omnibox resolve: search", 1_000_000, || {
        black_box(resolve(black_box("fastest private browser")).is_some());
    });

    bench("omnibox resolve: bare host", 1_000_000, || {
        black_box(resolve(black_box("helium.computer")).is_some());
    });

    bench("omnibox resolve: bang", 1_000_000, || {
        black_box(resolve(black_box("!gh alice")).is_some());
    });

    bench("cosmetic stylesheet build (generic)", 200_000, || {
        black_box(filter.cosmetic_css().len());
    });

    bench("cosmetic stylesheet build (site page)", 200_000, || {
        black_box(filter.cosmetic_css_for(black_box("www.nytimes.com")).len());
    });

    println!();
    println!("generic cosmetic stylesheet: {} bytes", session.cosmetic_css().len());
    println!(
        "session: {} requests, {} blocked",
        session.stats().requests,
        session.stats().blocked
    );
}
