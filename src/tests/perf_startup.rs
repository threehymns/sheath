//! Startup benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), and the first
//! thumbnail pass in the grid before the viewport has been sized.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_grid_thumb_startup -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::Layout;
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

// The first thumbnail pass in the grid, before layout has sized the viewport: the rows view
// is still all zeros, so the grid reads one column and its row count is the folder's entry
// count. Each sample times the one request pass a fresh app makes, so the median is what
// landing in a large folder of pictures pays to queue thumbnails on the poll thread before
// the first frame sizes the window for real.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_grid_thumb_startup() {
    const ENTRIES: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    let png = {
        use image::codecs::png::PngEncoder;
        use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
        let picture = RgbaImage::from_pixel(32, 32, Rgba([30, 160, 200, 255]));
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(picture.as_raw(), 32, 32, ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    };
    for i in 0..ENTRIES {
        std::fs::write(dir.path().join(format!("img{i:05}.png")), &png).unwrap();
    }
    let probe = {
        let mut app = app(&dir);
        app.layout = Layout::Grid;
        app
    };
    assert_eq!(probe.listing.len(), ENTRIES, "every picture is listed");
    assert!(probe.is_grid(), "the probe app is in the grid");
    assert_eq!(
        probe.rows_view, [0.0; 4],
        "no layout has sized the viewport yet"
    );
    assert_eq!(
        (0..probe.listing.len())
            .filter_map(|i| probe.listing.row(i))
            .filter(|entry| entry.is_image)
            .count(),
        ENTRIES,
        "every entry is a picture"
    );
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let mut app = app(&dir);
        app.layout = Layout::Grid;
        app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
        let at = Instant::now();
        app.request_thumbs();
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        black_box(&app);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_grid_thumb_startup request_thumbs in the grid before layout, {ENTRIES} \
         pictures: median {median:.3} ms per fresh app (median of 21)"
    );
}
