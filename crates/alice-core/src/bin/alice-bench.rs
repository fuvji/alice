//! Repeatable micro-benchmarks for the engine hot paths.
//!
//! Run with `cargo run --release -p alice-core --bin alice-bench`.
//! Every number printed is measured on the host that runs it; nothing here is
//! an estimate, a target, or a vendor claim. One operation per timed iteration.

use std::hint::black_box;
use std::time::Instant;

use alice_core::{FilterEngine, ResourceType, Session, Settings, Url};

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
        "{:<38} {:>10.1} ns/op {:>12.2} Mops/s",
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

    let filter = FilterEngine::bundled();
    let stats = filter.stats();
    println!(
        "filter set: {} hosts, {} exceptions, {} cosmetic rules",
        stats.rules, stats.exceptions, stats.cosmetic
    );
    println!();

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

    println!();
    println!("cosmetic stylesheet: {} bytes", session.cosmetic_css().len());
    println!(
        "session: {} requests, {} blocked",
        session.stats().requests,
        session.stats().blocked
    );
}
