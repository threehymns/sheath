//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder).
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_session_remember -- --ignored --nocapture --test-threads=1
//! ```

use crate::places::{Places, Section};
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
    session.flush();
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

// Remembering the folder being entered (`Session::remember`, the write entering a folder
// used to make before the listing reloads): alternating between two folders makes every
// call change the value, so no call can take the same-folder path -- before the write was
// deferred each one rewrote the session file, and after it each one only records the
// change the settled write lands. The same-folder loop is the guard's price alone: it
// keeps the folder already remembered, so it marks nothing owed. One explicit flush at
// the end (untimed) lands the last alternating value on both, which is the sanity check
// that the loops remembered what they meant to.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_session_remember() {
    const CALLS: usize = 200;
    const SAMPLES: usize = 21;
    let dir = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("alpha");
    let beta = dir.path().join("beta");
    let path = dir.path().join(crate::session::FILE);
    let mut session = Session::at(path.clone());
    session.remember(&alpha);
    session.flush();
    // Warm up the file write and the same-folder guard alike, untimed.
    for _ in 0..20 {
        session.remember(&beta);
        session.remember(&alpha);
    }
    session.flush();
    assert_eq!(
        Session::at(path.clone()).folder(),
        Some(alpha.as_path()),
        "the warm-up leaves alpha as the remembered folder"
    );
    let mut alternating = Vec::with_capacity(SAMPLES);
    let mut same = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let at = Instant::now();
        for i in 0..CALLS {
            let folder = if i % 2 == 0 { &alpha } else { &beta };
            session.remember(black_box(folder));
        }
        alternating.push(at.elapsed().as_secs_f64() * 1e3);
        // CALLS is even, so the alternating loop left beta standing.
        let at = Instant::now();
        for _ in 0..CALLS {
            session.remember(black_box(beta.as_path()));
        }
        same.push(at.elapsed().as_secs_f64() * 1e3);
    }
    session.flush();
    assert_eq!(
        Session::at(path).folder(),
        Some(beta.as_path()),
        "the last alternating value is the one the flush lands"
    );
    let alternating_ms = median_ms(&mut alternating);
    let same_ms = median_ms(&mut same);
    eprintln!(
        "perf_session_remember alternating: median {alternating_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); same-folder: median {same_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        alternating_ms * 1e6 / CALLS as f64,
        same_ms * 1e6 / CALLS as f64
    );
}
