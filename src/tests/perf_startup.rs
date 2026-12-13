//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, settling a picker request's start
//! folder, and loading the sidebar places from a missing file (so every home-anchored builtin
//! resolves its folder).
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_pick_settle -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! ```

use crate::places::{Places, Section};
use crate::session::Session;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn median_timed(calls: usize, mut run: impl FnMut()) -> f64 {
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..calls {
            run();
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    median_ms(&mut samples)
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

// Settling a picker request stats the start folder's ancestors until one survives. The timed
// loop is `parse` plus `settle_start` -- the work `pick::request()` did on every call before
// it settled once per process -- against one `is_dir` per call, so the gap is the ancestor
// walk a gone folder pays (and the stat a folder that is there used to pay twice).
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_settle() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("a").join("b").join("c").join("d").join("e");
    std::fs::create_dir_all(&deep).unwrap();
    let gone = deep.join("gone").join("deeper");

    let settle = |start: &std::path::Path| {
        let args = vec![
            "--pick".to_owned(),
            "--in".to_owned(),
            start.display().to_string(),
        ];
        crate::app::pick::settle_start(crate::app::pick::parse(&args).unwrap().unwrap())
    };
    assert_eq!(
        settle(&deep).start.as_deref(),
        Some(deep.as_path()),
        "a deep folder that is there settles on itself"
    );
    assert_eq!(
        settle(&gone).start.as_deref(),
        Some(deep.as_path()),
        "a deep folder that has gone settles on its nearest surviving parent"
    );
    assert!(crate::vfs::is_dir(&deep) && !crate::vfs::is_dir(&gone));

    for _ in 0..100 {
        black_box(settle(&deep));
        black_box(settle(&gone));
    }
    let existing_ms = median_timed(CALLS, || black_box(settle(&deep)));
    let existing_base_ms = median_timed(CALLS, || black_box(crate::vfs::is_dir(&deep)));
    let gone_ms = median_timed(CALLS, || black_box(settle(&gone)));
    let gone_base_ms = median_timed(CALLS, || black_box(crate::vfs::is_dir(&gone)));
    eprintln!(
        "perf_pick_settle existing deep: median {existing_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); is_dir baseline: median {existing_base_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        existing_ms * 1e6 / CALLS as f64,
        existing_base_ms * 1e6 / CALLS as f64
    );
    eprintln!(
        "perf_pick_settle gone deep: median {gone_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); is_dir baseline: median {gone_base_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        gone_ms * 1e6 / CALLS as f64,
        gone_base_ms * 1e6 / CALLS as f64
    );
}
