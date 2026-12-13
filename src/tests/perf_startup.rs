//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), and reading a
//! folder's rows on the scan worker.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_entry_read -- --ignored --nocapture --test-threads=1
//! ```

use crate::app::Entry;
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

// Reading a folder builds one `Entry` per row on the scan worker, before the first frame
// can show any of them: every row's kind text, permission string, name key and dates are
// formed there. The timed loop is that read (`Entry::read` over a fresh `read_dir`, the
// per-entry half of `Scan::read` without its sort) over a folder built once outside the
// timed region, so the median is what forming 20k rows costs. The assertions before it pin
// the known kinds and image flags — mixed-case extensions included — so a faster read has
// to offer the same rows.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_entry_read() {
    const COUNT: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..COUNT {
        let ext = match i % 3 {
            0 => "txt",
            1 => "png",
            _ => "weird",
        };
        std::fs::write(root.join(format!("file{i:05}.{ext}")), "x").unwrap();
    }
    std::fs::write(root.join("UPPER.TXT"), "x").unwrap();
    std::fs::write(root.join("PHOTO.PNG"), "x").unwrap();
    std::fs::write(root.join("blob.WeIrD"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("file00000.txt"), root.join("link-to-text")).unwrap();
    let expected = COUNT + 3 + usize::from(cfg!(unix));
    let read_rows = |root: &std::path::Path| -> Vec<Entry> {
        crate::vfs::read_dir(root)
            .unwrap()
            .flatten()
            .filter_map(|item| Entry::read(&item))
            .collect()
    };
    let rows = read_rows(root);
    assert_eq!(rows.len(), expected, "every fixture row reads back");
    let by_name = |name: &str| {
        rows.iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("the {name} row reads back"))
    };
    let text = by_name("file00000.txt");
    assert_eq!(text.kind(), "Text document");
    assert!(!text.is_image);
    let png = by_name("file00001.png");
    assert_eq!(png.kind(), "PNG image");
    assert!(png.is_image);
    let weird = by_name("file00002.weird");
    assert_eq!(weird.kind(), "WEIRD file");
    assert!(!weird.is_image);
    assert_eq!(by_name("UPPER.TXT").kind(), "Text document");
    assert!(!by_name("UPPER.TXT").is_image);
    assert_eq!(by_name("PHOTO.PNG").kind(), "PNG image");
    assert!(by_name("PHOTO.PNG").is_image);
    assert_eq!(by_name("blob.WeIrD").kind(), "WEIRD file");
    assert!(!by_name("blob.WeIrD").is_image);
    #[cfg(unix)]
    {
        let link = by_name("link-to-text");
        assert!(link.is_symlink);
        assert_eq!(link.kind(), "Alias");
        assert!(!link.is_image);
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        let rows = read_rows(root);
        black_box(rows.len());
        black_box(rows.iter().map(|entry| entry.kind().len()).sum::<usize>());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(rows.len(), expected);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_entry_read Entry::read loop: median {median:.3} ms per scan of {expected} entries \
         ({:.0} ns/entry)",
        median * 1e6 / expected as f64
    );
}
