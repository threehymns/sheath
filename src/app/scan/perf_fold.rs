//! The folded name compares behind search, the archive filter and typeahead: a pin against
//! the `name.to_lowercase()` reference they replaced, plus an ignored bench for the case
//! that used to allocate per row, a non-ASCII query run over a folder half ASCII names.
//!
//! Run the bench with:
//!
//! ```sh
//! cargo test --release perf_folded_non_ascii -- --ignored --nocapture --test-threads=1
//! ```

use super::{contains_folded, starts_with_folded};
use std::hint::black_box;
use std::time::Instant;

/// Both folded compares track `name.to_lowercase()` on already-lowered queries (what the
/// callers pass), across ASCII names, accented names and the one-to-many `İ` expansion.
#[test]
fn folded_compares_match_the_lowercase_reference() {
    let long_no_match = format!("{}-000000.txt", "\u{e9}".repeat(120));
    let long_late_match = format!("{}-z.txt", "\u{e9}".repeat(120));
    let names = [
        "Notes.txt",
        "CAF\u{c9}-notes.txt",
        "caf\u{e9}.txt",
        "\u{130}stanbul.txt",
        "\u{130}i\u{307}x",
        "Stra\u{df}e.txt",
        "R\u{e9}sum\u{e9}.md",
        "plain.txt",
        long_no_match.as_str(),
        long_late_match.as_str(),
        "",
    ];
    let queries = [
        "",
        "notes",
        "caf\u{e9}",
        "\u{e9}",
        "i\u{307}st",
        "\u{307}st",
        "i\u{307}x",
        "ist",
        "stra\u{df}e",
        "strasse",
        "r\u{e9}sum\u{e9}",
        "plain",
        "txt",
        "z",
        "zzz",
    ];
    for name in names {
        let lowered = name.to_lowercase();
        for query in queries {
            assert_eq!(
                contains_folded(name, query),
                lowered.contains(query),
                "contains_folded({name:?}, {query:?})"
            );
            assert_eq!(
                starts_with_folded(name, query),
                lowered.starts_with(query),
                "starts_with_folded({name:?}, {query:?})"
            );
        }
    }
}

/// 20,000 names, half ASCII and half accented (lower- and uppercase), against the non-ASCII
/// query `café`, which matches only the accented half. Before the streaming fold, the
/// non-ASCII query put every row, ASCII ones included, through a `name.to_lowercase()` copy.
#[test]
#[ignore]
fn perf_folded_non_ascii() {
    let query = "caf\u{e9}";
    let mut names: Vec<String> = (0..10_000).map(|i| format!("file-{i:05}.txt")).collect();
    names.extend((0..5_000).map(|i| format!("caf\u{e9}-{i:05}.txt")));
    names.extend((0..5_000).map(|i| format!("CAF\u{c9}-{i:05}.txt")));

    // The folded compare must keep the exact match set of the copying reference.
    let folded: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| contains_folded(name, query))
        .map(|(index, _)| index)
        .collect();
    let reference: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.to_lowercase().contains(query))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(folded, reference, "identical match sets for `{query}`");
    assert_eq!(folded.len(), 10_000, "only the accented half matches");

    // One warm pass, then timed passes of one keystroke over the folder.
    black_box(
        names
            .iter()
            .filter(|name| contains_folded(name, query))
            .count(),
    );
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        let hits = names
            .iter()
            .filter(|name| contains_folded(name, query))
            .count();
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        black_box(hits);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    println!(
        "perf_folded_non_ascii: {median:.3} ms median per pass over {} names ({} matches, query `{query}`)",
        names.len(),
        folded.len()
    );
}
