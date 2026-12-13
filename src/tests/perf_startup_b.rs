//! Startup benchmarks, part two: the later-startup benches that outgrew
//! `perf_startup.rs` (see that file for the launch checks). Ignored by default.
//!
//! ```sh
//! cargo test --release perf_closed_pane_poll -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_session_remember -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_config_watch_open -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_grid_thumb_startup -- --ignored --nocapture --test-threads=1
//! ```

use crate::session::Session;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// A frame poll with the terminal pane closed and no shell behind it. The timed loop is the
// whole `App::poll`, which ends in `poll_terminal`: before the closed-pane gate that step
// measures the mono font, takes the theme and drains the (absent) shell on every poll, so
// the median is what the gate removes from an idle window's poll. A collapsed pane with a
// running shell is a different state — its drain still runs — and is not this bench's
// closed-and-no-session setup.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_closed_pane_poll() {
    use rune::Tx;

    const CALLS: usize = 500;
    let dir = super::helpers::fixture();
    let mut app = super::helpers::app(&dir);
    assert!(
        !app.term.is_open() && !app.term.has_session(),
        "the bench needs a closed pane with no shell behind it"
    );
    let mut clock = 0.0;
    let mut poll_once = |app: &mut crate::app::App| {
        let mut tx = Tx::default();
        black_box(crate::app::poll(app, clock, &mut tx));
        clock += 1.0 / 60.0;
    };
    for _ in 0..200 {
        poll_once(&mut app);
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            poll_once(&mut app);
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    assert!(
        !app.term.is_open() && !app.term.has_session(),
        "polling a closed pane must not open one or start a shell"
    );
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_closed_pane_poll App::poll closed pane: median {median:.3} ms per {CALLS} polls \
         ({:.0} ns/poll)",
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

// Opening the config watcher at startup: `setup` asks the store to watch its folder before
// the first frame, and opening a watcher (making the folder, building the platform watcher
// and watching the folder) is work the calling thread pays. Each timed call opens a watch on
// a fresh store in a temp config folder and drops the store again, so the median is the
// open-plus-teardown cost charged to the caller; an open handed to a worker instead reports
// that handoff here and lands in a later `poll`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_config_watch_open() {
    const CALLS: usize = 20;
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    // Untimed warm-up, so the first platform watcher does not charge its one-off init here.
    for _ in 0..5 {
        let mut store = crate::config::Store::at(dir.path().to_path_buf());
        store.watch(wake.clone());
        black_box(store.write_error.as_deref());
    }
    // Stores are made before the clock starts, so the timed span is the watch open and the
    // drop that tears it down, not the startup read each store already did.
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let mut stores: Vec<_> = (0..CALLS)
            .map(|_| crate::config::Store::at(dir.path().to_path_buf()))
            .collect();
        let at = Instant::now();
        for store in &mut stores {
            store.watch(wake.clone());
            black_box(store.write_error.as_deref());
        }
        drop(stores);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_config_watch_open Store::watch+drop: median {median:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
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
