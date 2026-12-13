//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder). The rules-parse
//! bench times parsing a document of `~/` path rules against its absolute-path equivalent, so
//! the repeated home resolution inside one parse is the gap between the two medians.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_rules_parse_home -- --ignored --nocapture --test-threads=1
//! ```

use crate::places::{Places, Section};
use crate::rules::Rules;
use crate::session::Session;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// The saved-folder check at startup: the folder is gone, and startup already knows it
// (`Some(false)` below, the answer its own check paid for). The timed `dropped_folder`
// loop is compared against one `is_dir` per call -- the single stat that answer cost --
// so the gap is the re-stat the check pays on top of knowing.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_session_stats() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    let mut session = Session::at(dir.path().join(crate::session::FILE));
    session.remember(&gone);
    let loaded = Session::at(dir.path().join(crate::session::FILE));
    assert_eq!(
        loaded.dropped_folder(dir.path(), Some(false)),
        Some(gone.as_path()),
        "the saved folder is gone and the opened one is not it"
    );
    assert!(
        !crate::vfs::is_dir(&gone),
        "the saved folder really is gone"
    );
    for _ in 0..CALLS {
        black_box(loaded.dropped_folder(dir.path(), Some(false)));
        black_box(crate::vfs::is_dir(&gone));
    }
    let mut dropped = Vec::with_capacity(21);
    let mut baseline = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(loaded.dropped_folder(dir.path(), Some(false)));
        }
        dropped.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(crate::vfs::is_dir(&gone));
        }
        baseline.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let dropped_ms = median_ms(&mut dropped);
    let baseline_ms = median_ms(&mut baseline);
    eprintln!(
        "perf_session_stats dropped_folder: median {dropped_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); is_dir baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        dropped_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64
    );
}

// Loading the places from a missing file adopts every builtin, and each home-anchored one
// (Home plus the four under-home folders) resolves the home folder for its path. The timed
// loop is the whole load, so the median is what the repeated home resolution costs inside it.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_places_load() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join(crate::places::FILE);
    let first = Places::at(missing.clone());
    match crate::app::home_dir() {
        Some(home) => assert_eq!(
            first.get("home").map(|place| place.path.as_path()),
            Some(home.as_path()),
            "a missing places file still adopts the home builtin at the home folder"
        ),
        None => assert!(
            first.get("home").is_none(),
            "with no home folder there is no home builtin to adopt"
        ),
    }
    assert!(
        !first.places(Section::Locations).is_empty(),
        "the location builtins adopt even from a missing file"
    );
    for _ in 0..100 {
        black_box(
            Places::at(missing.clone())
                .places(Section::Favourites)
                .len(),
        );
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(
                Places::at(missing.clone())
                    .places(Section::Favourites)
                    .len(),
            );
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_places_load Places::at(missing): median {median:.3} ms per {CALLS} loads \
         ({:.0} ns/load)",
        median * 1e6 / CALLS as f64
    );
}

// Parsing the rules at startup compiles every matcher's path pattern, and a `~/` pattern
// resolves the home folder (`HOME` env plus an `is_dir` stat) as it compiles. The timed
// loop parses a document of `RULES` `~/` rules against the same document spelled with the
// absolute home path, so the gap between the medians is the per-matcher home resolution
// inside one parse (the document is KDL-parsed once, outside the timing, as the store's
// cached document is by the time `reload_rules` parses it).
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_rules_parse_home() {
    const RULES: usize = 1_000;

    fn doc(prefix: &str, rules: usize) -> kdl::KdlDocument {
        let mut text = String::new();
        for i in 0..rules {
            text.push_str(&format!(
                "entry-rule \"bench-{i}\" {{\n    match path=\"{prefix}/proj-{i}/**\"\n    \
                 hidden #true\n}}\n"
            ));
        }
        text.parse().expect("the bench rules parse as KDL")
    }

    fn parsed(doc: &kdl::KdlDocument) -> Rules {
        Rules::parse(doc).expect("the bench rules parse")
    }

    let home = crate::app::home_dir();
    let absolute = home
        .as_ref()
        .map(|home| home.display().to_string())
        .unwrap_or_else(|| "/home/you".to_owned());
    let home_doc = doc("~", RULES);
    let absolute_doc = doc(&absolute, RULES);
    assert_eq!(parsed(&home_doc).rules.len(), RULES, "every staged ~/ rule parses");
    assert_eq!(parsed(&absolute_doc).rules.len(), RULES, "every staged absolute rule parses");
    if let Some(home) = &home {
        let probe_path = home.join("proj-0").join("file");
        let probe = probe_path.display().to_string();
        let entry = crate::rules::EntryRef {
            path: &probe,
            name: "file",
            is_dir: false,
        };
        assert_eq!(
            parsed(&home_doc).hidden(&entry),
            Some(true),
            "~/proj-0/** covers a file under the home folder"
        );
    }
    for _ in 0..3 {
        black_box(parsed(&home_doc).rules.len());
        black_box(parsed(&absolute_doc).rules.len());
    }
    let mut home_samples = Vec::with_capacity(21);
    let mut absolute_samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        black_box(parsed(&home_doc).rules.len());
        home_samples.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        black_box(parsed(&absolute_doc).rules.len());
        absolute_samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let home_ms = median_ms(&mut home_samples);
    let absolute_ms = median_ms(&mut absolute_samples);
    eprintln!(
        "perf_rules_parse_home {RULES} rules: ~ median {home_ms:.3} ms per parse \
         ({:.0} ns/parse, {:.0} ns/rule); absolute median {absolute_ms:.3} ms per parse \
         ({:.0} ns/parse, {:.0} ns/rule)",
        home_ms * 1e6,
        home_ms * 1e6 / RULES as f64,
        absolute_ms * 1e6,
        absolute_ms * 1e6 / RULES as f64
    );
}
