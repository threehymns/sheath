//! `Listing::apply` under a `~` path rule: the pass every search keystroke pays. The rows carry
//! real paths under a temporary home, and `HOME` points at it (as `perf_is_home_path` does), so
//! the `~/file*` arm expands exactly like the absolute arm's pattern — the difference between
//! them is only what the unfixed code paid per row to expand it. Run with:
//!
//! ```sh
//! cargo test --release perf_rules_home_apply -- --ignored --nocapture --test-threads=1
//! ```

use crate::app::{Entry, Listing};
use crate::rules::{Rules, quote};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_rules_home_apply() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: the bench runs alone (`--test-threads=1`); HOME is restored below.
    let previous = std::env::var_os("HOME");
    unsafe { std::env::set_var("HOME", home.path()) };

    let make_rows = || -> Vec<Entry> {
        (0..20_000)
            .map(|i| {
                let name = format!("file{i:05}.txt");
                let mut entry = Entry::fixture(&name, false);
                entry.path = home.path().join(&name);
                entry
            })
            .collect()
    };
    let parse = |text: &str| {
        let doc: kdl::KdlDocument = text.parse().expect("the bench rule parses");
        Rules::parse(&doc).expect("the bench rule parses")
    };
    let tilde =
        parse("entry-rule \"bench-home\" {\n    match path=\"~/file*\"\n    hidden #true\n}\n");
    let absolute_pattern = format!("{}/file*", home.path().display());
    let absolute = parse(&format!(
        "entry-rule \"bench-absolute\" {{\n    match path={}\n    hidden #true\n}}\n",
        quote(&absolute_pattern)
    ));
    let none = Rules::default();

    for (label, rules, expected) in [
        ("~-pattern", &tilde, 0usize),
        ("absolute", &absolute, 0),
        ("no-rules", &none, 20_000),
    ] {
        let mut listing = Listing::default();
        listing.adopt(make_rows());
        listing.apply("", None, rules, false);
        assert_eq!(
            listing.len(),
            expected,
            "perf_rules_home_apply {label}: the bench rule must match every fixture row \
             before its cost is timed"
        );
        assert_eq!(
            listing.total(),
            expected,
            "perf_rules_home_apply {label}: the unhidden count must match the shown rows \
             before the recount cost is timed"
        );
        for _ in 0..3 {
            listing.apply("", None, rules, false);
        }
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let at = Instant::now();
            listing.apply("", None, rules, false);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        println!(
            "perf_rules_home_apply {label:<16} median {median:.3} ms mean {mean:.3} ms \
             rows={} total={}",
            listing.len(),
            black_box(listing.total())
        );
    }

    unsafe {
        match &previous {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }
}
