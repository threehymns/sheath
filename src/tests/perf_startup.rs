//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), and sorting a
//! freshly read folder's rows at landing.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_sort_rows_index -- --ignored --nocapture --test-threads=1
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

// The landing sort of a fresh scan (`sort_rows` in `Scan::read`): at 20,000 and 100,000 rows
// the sort itself, not a header click's worker round-trip, is the startup work. The name
// column pays a collation per comparison and the size column is a scalar compare, so the
// pair says how much of the time is moving whole entries versus comparing their fields.
// Each rep rebuilds the shuffled rows outside the timer; the median of 21 is reported.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_sort_rows_index() {
    use crate::app::Entry;
    use crate::app::listing::sort_rows;
    use rune_kit::SortDir;

    fn shuffled(count: usize) -> Vec<String> {
        let mut names: Vec<String> = (0..count).map(|i| format!("file{i}.txt")).collect();
        // Deterministic xorshift shuffle, so runs are comparable without a rand dependency.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in (1..names.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = (state % (i as u64 + 1)) as usize;
            names.swap(i, j);
        }
        names
    }

    fn rows(names: &[String]) -> Vec<Entry> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut entry = Entry::fixture(name, false);
                entry.size = (i as u64).wrapping_mul(2_654_435_761) % 1_000_003;
                entry
            })
            .collect()
    }

    for count in [20_000usize, 100_000] {
        let names = shuffled(count);
        for column in ["name", "size"] {
            let mut warm = rows(&names);
            sort_rows(&mut warm, column, SortDir::Ascending, false);
            black_box(&warm[0].name);
            let mut samples = Vec::with_capacity(21);
            for _ in 0..21 {
                let mut entries = rows(&names);
                let at = Instant::now();
                sort_rows(&mut entries, column, SortDir::Ascending, false);
                samples.push(at.elapsed().as_secs_f64() * 1e3);
                black_box(&entries[0].name);
                black_box(&entries[entries.len() - 1].name);
            }
            eprintln!(
                "perf_sort_rows_index sort_rows {column} {count}: median {:.2} ms (reps=21)",
                median_ms(&mut samples)
            );
        }
    }
}
