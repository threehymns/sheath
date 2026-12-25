//! Entry-rule listing-pin timing, ignored by default: many exact path pinned rules over a
//! 20,000-row listing, comparing the linear `Rules::hidden` oracle with the per-pass indexed
//! entry plan the listing uses.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_rules_hidden -- --ignored --nocapture --test-threads=1
//! ```

use crate::rules::{EntryRef, Rules};
use std::hint::black_box;
use std::time::Instant;

const ROWS: usize = 20_000;

fn parsed(text: &str) -> Rules {
    let doc: kdl::KdlDocument = text.parse().expect("the bench rules parse");
    Rules::parse(&doc).expect("the bench rules parse")
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn bench(pins: usize) {
    let mut config = String::new();
    for index in 0..pins {
        config.push_str(&format!(
            "entry-rule \"pin-{index}\" {{\n    match path=\"/w/folder{index}/file.txt\"\n    hidden #true\n}}\n"
        ));
    }
    config.push_str("entry-rule \"logs\" {\n    match name=\"*.log\"\n    hidden #true\n}\n");
    let rules = parsed(&config);
    let rows: Vec<(String, String)> = (0..ROWS)
        .map(|index| {
            let path = format!("/w/folder{index}/file.txt");
            let name = if index % 50 == 0 {
                format!("file{index}.log")
            } else {
                format!("file{index}.txt")
            };
            (path, name)
        })
        .collect();
    let entries: Vec<EntryRef<'_>> = rows
        .iter()
        .map(|(path, name)| EntryRef {
            path,
            name,
            is_dir: false,
        })
        .collect();
    let old_count: usize = entries
        .iter()
        .filter(|entry| rules.hidden(entry) == Some(true))
        .count();
    let plan = rules.entry_plan();
    let new_count: usize = entries
        .iter()
        .filter(|entry| plan.hidden(&rules, entry) == Some(true))
        .count();
    assert_eq!(old_count, new_count, "both paths must hide the same rows");

    let mut old_samples = Vec::with_capacity(3);
    let mut new_samples = Vec::with_capacity(5);
    for _ in 0..3 {
        let at = Instant::now();
        let mut count = 0usize;
        for entry in &entries {
            count += usize::from(black_box(rules.hidden(entry)) == Some(true));
        }
        old_samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(count, old_count);
    }
    for _ in 0..5 {
        let at = Instant::now();
        let mut count = 0usize;
        for entry in &entries {
            count += usize::from(black_box(plan.hidden(&rules, entry)) == Some(true));
        }
        new_samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(count, new_count);
    }
    let old = median(&mut old_samples);
    let new = median(&mut new_samples);
    println!(
        "perf_rules_hidden {pins} exact pins + 1 wildcard over {ROWS} rows: \
         linear {old:.3} ms, indexed {new:.3} ms, {:.1}x ({new_count} hidden)",
        old / new
    );
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_rules_hidden() {
    bench(100);
    bench(500);
}

fn bench_bucket(kind: &str, count: usize) {
    let mut config = String::new();
    for index in 0..count {
        let matcher = match kind {
            "extension" => format!("extension=\"e{index}\""),
            "name" => format!("name=\"item{index}.dat\""),
            _ => format!("name=\"*.e{index}\""),
        };
        config.push_str(&format!(
            "entry-rule \"r-{index}\" {{\n    match {matcher}\n    hidden #true\n}}\n"
        ));
    }
    let rules = parsed(&config);
    let rows: Vec<(String, String)> = (0..ROWS)
        .map(|index| {
            let name = match kind {
                "name" => format!("item{index}.dat"),
                _ => format!("item{index}.e{}", index % count),
            };
            (format!("/w/d{}/item{index}", index % 100), name)
        })
        .collect();
    let entries: Vec<EntryRef<'_>> = rows
        .iter()
        .map(|(path, name)| EntryRef {
            path,
            name,
            is_dir: false,
        })
        .collect();
    let old_count: usize = entries
        .iter()
        .filter(|entry| rules.hidden(entry) == Some(true))
        .count();
    let plan = rules.entry_plan();
    let new_count: usize = entries
        .iter()
        .filter(|entry| plan.hidden(&rules, entry) == Some(true))
        .count();
    assert_eq!(old_count, new_count, "both paths must hide the same rows");
    let mut old_samples = Vec::with_capacity(3);
    let mut new_samples = Vec::with_capacity(5);
    for _ in 0..3 {
        let at = Instant::now();
        let mut hidden = 0usize;
        for entry in &entries {
            hidden += usize::from(black_box(rules.hidden(entry)) == Some(true));
        }
        old_samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(hidden, old_count);
    }
    for _ in 0..5 {
        let at = Instant::now();
        let mut hidden = 0usize;
        for entry in &entries {
            hidden += usize::from(black_box(plan.hidden(&rules, entry)) == Some(true));
        }
        new_samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(hidden, new_count);
    }
    let old = median(&mut old_samples);
    let new = median(&mut new_samples);
    println!(
        "perf_rules_hidden {kind} {count} rules over {ROWS} rows: \
         linear {old:.3} ms, indexed {new:.3} ms, {:.1}x ({new_count} hidden)",
        old / new
    );
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_rules_hidden_buckets() {
    for kind in ["extension", "name", "suffix"] {
        bench_bucket(kind, 100);
        bench_bucket(kind, 500);
    }
}
