//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder).
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_views_parse -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load_large -- --ignored --nocapture --test-threads=1
//! ```

use crate::places::{Places, Section};
use crate::session::Session;
use crate::views::Views;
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

// Parsing the remembered views at startup: the file the app itself writes is capped, but a
// hand-edited or merged file can hold far more folders than the cap, duplicates included, and
// the load used to rescan and shift the whole list for every node before trimming it. Each
// generated file ends with a second entry for its first folder, so the assertions pin the
// keep-last, newest-position reading the timed loads must preserve.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_views_parse() {
    let dir = tempfile::tempdir().unwrap();
    for count in [200usize, 2_000, 20_000] {
        let mut text = String::new();
        for index in 0..count {
            text.push_str(&format!(
                "folder \"/tmp/perf-views/{index}\" {{\n    layout \"grid\"\n    sort \"name\"\n}}\n"
            ));
        }
        text.push_str("folder \"/tmp/perf-views/0\" {\n    layout \"list\"\n}\n");
        let file = dir.path().join(format!("views-{count}.kdl"));
        std::fs::write(&file, &text).unwrap();

        let first = Views::at(file.clone());
        assert_eq!(
            first.get(Path::new("/tmp/perf-views/0")).layout,
            Some(crate::app::Layout::List),
            "the last word for a duplicated folder wins"
        );
        assert_eq!(
            first
                .get(Path::new(&format!("/tmp/perf-views/{}", count - 1)))
                .layout,
            Some(crate::app::Layout::Grid),
            "the newest folders survive the cap on load"
        );
        for _ in 0..3 {
            black_box(
                Views::at(file.clone())
                    .get(Path::new("/tmp/perf-views/0"))
                    .layout,
            );
        }
        let mut samples = Vec::with_capacity(21);
        for _ in 0..21 {
            let at = Instant::now();
            black_box(
                Views::at(file.clone())
                    .get(Path::new("/tmp/perf-views/0"))
                    .layout,
            );
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        let median = median_ms(&mut samples);
        eprintln!(
            "perf_views_parse Views::at({count} folders): median {median:.3} ms per load \
             ({:.0} ns/load)",
            median * 1e6
        );
    }
}

// Loading a places file grown far past anything the app writes: every stored entry used to
// rescan the adopted list to drop an earlier entry with the same id, so the load grew with
// the square of the file. The generated file ends with a repeat of its first place, so the
// assertions pin the later-wins, newest-position reading the timed loads must preserve.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_places_load_large() {
    const ENTRIES: usize = 10_000;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(crate::places::FILE);
    let mut text = String::from("favourites {\n");
    for index in 0..ENTRIES {
        text.push_str(&format!(
            "    place \"folder:/tmp/perf-places/{index}\" name=\"place-{index}\" \
             path=\"/tmp/perf-places/{index}\"\n"
        ));
    }
    text.push_str(
        "    place \"folder:/tmp/perf-places/0\" name=\"place-0-again\" \
         path=\"/tmp/perf-places/0\"\n}\n",
    );
    std::fs::write(&file, &text).unwrap();

    let first = Places::at(file.clone());
    assert_eq!(
        first
            .get("folder:/tmp/perf-places/0")
            .map(|place| place.name.as_str()),
        Some("place-0-again"),
        "the later entry for a duplicated place wins"
    );
    let favourites = first.places(Section::Favourites);
    assert_eq!(
        favourites[ENTRIES - 1].id,
        "folder:/tmp/perf-places/0",
        "the duplicated place keeps its newest position, ahead of the adopted builtins"
    );
    assert_eq!(
        favourites[ENTRIES - 2].id,
        format!("folder:/tmp/perf-places/{}", ENTRIES - 1),
        "the place before it is the last distinct entry"
    );
    for _ in 0..3 {
        black_box(Places::at(file.clone()).places(Section::Favourites).len());
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        black_box(Places::at(file.clone()).places(Section::Favourites).len());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_places_load_large Places::at({ENTRIES} entries): median {median:.3} ms per load \
         ({:.0} ns/load)",
        median * 1e6
    );
}
