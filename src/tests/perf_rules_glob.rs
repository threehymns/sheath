//! Multi-star rule-glob timing, ignored by default: a parsed entry rule's matcher is asked
//! about 20,000 rows that do not match, as the listing pass asks per row on every scan
//! landing and search keystroke. The non-matching rows are the adversarial case: a matcher
//! that explores every way its stars could split the text pays that exploration in full
//! before it can say no.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_rules_glob -- --ignored --nocapture --test-threads=1
//! ```

use crate::rules::{EntryRef, Rules};
use std::hint::black_box;
use std::time::Instant;

const ROWS: usize = 20_000;

fn parsed(text: &str) -> Rules {
    let doc: kdl::KdlDocument = text.parse().expect("the bench rule parses");
    Rules::parse(&doc).expect("the bench rule parses")
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// One sample is `passes` sweeps of every row through the parsed rules. Every row must be
// seen and none may match: a bench that quietly timed matching (or missing) rows would not
// be measuring the search this exists for.
fn scenario(
    label: &str,
    rules: &Rules,
    entries: &[(String, String)],
    warmup_rows: usize,
    passes: usize,
    samples: usize,
) {
    let ask = |path: &str, name: &str| {
        let entry = EntryRef {
            path,
            name,
            is_dir: false,
        };
        usize::from(rules.hidden(&entry) == Some(true))
    };
    let mut matched = 0usize;
    let mut seen = 0usize;
    for (path, name) in entries.iter().take(warmup_rows) {
        seen += 1;
        matched += ask(path, name);
    }
    assert_eq!(
        seen, warmup_rows,
        "{label}: the warmup saw every staged row"
    );
    assert_eq!(
        matched, 0,
        "{label}: no staged row matches, by construction"
    );

    let mut ms = Vec::with_capacity(samples);
    for _ in 0..samples {
        matched = 0;
        seen = 0;
        let at = Instant::now();
        for _ in 0..passes {
            for (path, name) in entries {
                seen += 1;
                matched += black_box(ask(path, name));
            }
        }
        ms.push(at.elapsed().as_secs_f64() * 1e3 / passes as f64);
    }
    assert_eq!(
        seen,
        ROWS * passes,
        "{label}: every timed pass saw every row"
    );
    assert_eq!(matched, 0, "{label}: no row matched in the timed passes");
    println!(
        "perf_rules_glob {label} {ROWS} rows: median {:.3} ms per pass \
         (median of {samples} samples x {passes} pass(es), 0 matched)",
        median(&mut ms)
    );
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_rules_glob() {
    let name_rows: Vec<(String, String)> = (0..ROWS)
        .map(|_| {
            let name = "a".repeat(28);
            (name.clone(), name)
        })
        .collect();
    scenario(
        "name *a*a*a*a*b vs 28-a names",
        &parsed("entry-rule \"bench\" {\n    match name=\"*a*a*a*a*b\"\n    hidden #true\n}\n"),
        &name_rows,
        100,
        1,
        3,
    );

    let deep = format!(
        "/{}/{}/{}/{}/{}/{}/{}",
        "a".repeat(20),
        "b".repeat(20),
        "c".repeat(20),
        "a".repeat(20),
        "b".repeat(20),
        "c".repeat(20),
        "z".repeat(20),
    );
    let path_rows: Vec<(String, String)> = (0..ROWS)
        .map(|_| (deep.clone(), "file".to_owned()))
        .collect();
    scenario(
        "path **/a*/b*/c*/d vs deep paths",
        &parsed("entry-rule \"bench\" {\n    match path=\"**/a*/b*/c*/d\"\n    hidden #true\n}\n"),
        &path_rows,
        ROWS,
        10,
        5,
    );
}
