//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder).
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! ```

use crate::places::{Places, Section};
use crate::rules::{Rules, quote};
use crate::session::Session;
use std::hint::black_box;
use std::path::Path;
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

fn tilde_rules_doc(home: Option<&Path>, count: usize) -> kdl::KdlDocument {
    let mut text = String::new();
    for i in 0..count {
        let pattern = match home {
            Some(home) => quote(&format!("{}/bench-{i}/**", home.display())),
            None => quote(&format!("~/bench-{i}/**")),
        };
        text.push_str(&format!(
            "folder-rule \"bench-{i}\" {{ match path={pattern} layout grid }}\n"
        ));
    }
    text.parse().expect("the benchmark rules parse")
}

// Every `~/...` rule used to resolve and stat home at compile time, so a config with N tilde
// rules paid N sequential stats before the first frame. A parse now resolves home once when
// the first tilde rule needs it. Compare tilde rules against the same count of absolute rules;
// without slow metadata the ratio measures the repeated home stat, and under a slow-stat
// preload the absolute column keeps the KDL/compile cost while the tilde column shows how many
// round trips the parse still makes.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_startup_tilde_rules() {
    let Some(home) = crate::app::home_dir() else {
        eprintln!("perf_startup_tilde_rules: no home folder, skipping");
        return;
    };
    for count in [100usize, 1_000, 5_000] {
        for (label, home) in [("absolute", Some(home.as_path())), ("tilde", None)] {
            let doc = tilde_rules_doc(home, count);
            for _ in 0..3 {
                black_box(Rules::parse(&doc).expect("the benchmark rules parse"));
            }
            let reps = if count >= 5_000 { 7 } else { 15 };
            let mut samples = Vec::with_capacity(reps);
            for _ in 0..reps {
                let at = Instant::now();
                black_box(Rules::parse(&doc).expect("the benchmark rules parse"));
                samples.push(at.elapsed().as_secs_f64() * 1e3);
            }
            eprintln!(
                "perf_startup_tilde_rules {label:<8} {count:>5} rules: median {:.3} ms (reps={reps})",
                median_ms(&mut samples)
            );
        }
    }
}
