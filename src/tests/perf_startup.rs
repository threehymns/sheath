//! Startup benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), reading the
//! keybinds from an empty document over the defaults, the stall log append a slow frame
//! used to pay inline, reading a folder's rows on the scan worker, and sorting a freshly
//! read folder's rows at landing. The later startup benches live in `perf_startup_b.rs`,
//! and the font walk `spec()` used to start at launch is timed in rune-tty's own
//! `perf_fonts_startup` test binary instead, so its process-wide generation cannot be
//! landed by another test first.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_keybinds_read -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_stall_log_write -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_pick_saved_folder -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_apk_icon_seek -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_entry_read -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_sort_rows_index -- --ignored --nocapture --test-threads=1
//! ```

use crate::keybinds::Action;
use crate::places::{Places, Section};
use crate::session::Session;
use kdl::KdlDocument;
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

// Reading the keybinds from an empty document applies no entries over the defaults, so its
// cost beyond `defaults()` is the document parse, the conflict scan, and any render the load
// pays twice. The timed loop is that read against the `defaults()` baseline, so the gap
// between the medians is the second render plus the scan.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_keybinds_read() {
    const CALLS: usize = 1_000;
    let empty_doc = KdlDocument::new();
    let read = actions_kdl::keybinds::read::<Action>(Some(&empty_doc));
    let defaults = actions::Keybinds::<Action>::defaults();
    assert_eq!(
        read.chord(Action::Rename),
        defaults.chord(Action::Rename),
        "an empty document leaves the default chords alone"
    );
    assert_eq!(
        read.accelerator(Action::Rename),
        defaults.accelerator(Action::Rename),
        "and the read binds are rendered like the defaults"
    );
    for _ in 0..CALLS {
        black_box(actions_kdl::keybinds::read::<Action>(Some(&empty_doc)));
        black_box(actions::Keybinds::<Action>::defaults());
    }
    let mut reads = Vec::with_capacity(21);
    let mut baselines = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(actions_kdl::keybinds::read::<Action>(Some(&empty_doc)));
        }
        reads.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(actions::Keybinds::<Action>::defaults());
        }
        baselines.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let read_ms = median_ms(&mut reads);
    let baseline_ms = median_ms(&mut baselines);
    eprintln!(
        "perf_keybinds_read read(empty): median {read_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); defaults baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); gap: {:.0} ns/call",
        read_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64,
        (read_ms - baseline_ms) * 1e6 / CALLS as f64
    );
}

// The stall log's append, as `stall::write` runs it inline on the frame thread: make the
// config folder, open the log appending, write one line. `write` itself cannot be timed here
// — under `cfg(test)` it short-circuits to a thread-local vec — so the timed sequences replay
// its file work against a temp folder: the full sequence against the open-append alone, which
// is all that remains once the folder's creation is dropped (setup already made it) and the
// append runs on the watchdog thread. The gap is what a slow first frame paid before its
// first paint.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_stall_log_write() {
    use std::io::Write as _;
    use std::path::Path;

    const CALLS: usize = 1_000;
    const LINE: &str =
        "2026-11-20 01:09:03Z no frame finished for 0.3 s while showing /home/reader";
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    // The sequence a slow frame pays today, the folder's creation included.
    let with_create = |dir: &Path, line: &str| {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("sheath.log"))
        {
            black_box(writeln!(file, "{line}"));
        }
    };
    // The same append without making the folder again.
    let open_append = |dir: &Path, line: &str| {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("sheath.log"))
        {
            black_box(writeln!(file, "{line}"));
        }
    };
    for _ in 0..100 {
        with_create(&config, LINE);
        open_append(&config, LINE);
    }
    assert!(
        std::fs::metadata(config.join("sheath.log")).is_ok_and(|meta| meta.len() > 0),
        "the timed sequences really append to the log"
    );
    let mut created = Vec::with_capacity(21);
// The appearance seed at startup: one small session file read for its `appearance` node
// alone, against the same read on a missing file (no seed). This prices the seed's own
// cost only; it cannot measure the portal wait the seed replaces, which lives in Rune
// behind a process-wide once (the first answer's 100 ms bound) no in-process test can
// re-arm. That saving needs the subprocess check in the fix's commit body: time to first
// frame with and without a seeded appearance while the portal is slow to answer.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_appearance_seed() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::session::FILE);
    std::fs::write(
        &path,
        format!(
            "folder \"{}\"\ncolumns kind=150.0 size=92.0 date=158.0\n\
             pane 200.0\nsidebar-width 240.0\ninspector-width 300.0\n\
             sidebar-open #true\nappearance dark=#true reduced-motion=#false\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let missing = dir.path().join("missing.kdl");
    assert_eq!(
        crate::session::appearance_seed_at(&path),
        Some(rune::Appearance {
            dark: Some(true),
            reduced_motion: false,
        }),
        "the fixture seeds the appearance it names"
    );
    for _ in 0..CALLS {
        black_box(crate::session::appearance_seed_at(&path));
        black_box(crate::session::appearance_seed_at(&missing));
    }
    let mut seeded = Vec::with_capacity(21);
    let mut baseline = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            with_create(&config, LINE);
        }
        created.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            open_append(&config, LINE);
        }
        baseline.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let created_ms = median_ms(&mut created);
    let baseline_ms = median_ms(&mut baseline);
    eprintln!(
        "perf_stall_log_write create+open+append: median {created_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); open-append baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        created_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn apk_png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
    let image = RgbaImage::from_pixel(width, height, Rgba(color));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

/// A tiny package whose launcher icon the name fallback picks, the shape the thumbnail
/// tests build, plus -- for the padded one -- a stored entry the icon decode never reads,
/// so the file on disk grows without the picture changing.
/// `padding` is a whole number of mebibytes.
#[cfg(not(target_arch = "wasm32"))]
fn write_bench_apk(path: &std::path::Path, padding: usize) {
    use std::io::Write;
    let small = apk_png_bytes(16, 16, [200, 40, 40, 255]);
    let large = apk_png_bytes(96, 96, [40, 90, 200, 255]);
    let mut package = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, picture) in [
        ("res/mipmap-mdpi/ic_launcher.png", &small),
        ("res/mipmap-xxxhdpi/ic_launcher.png", &large),
    ] {
        package.start_file(name, options).unwrap();
        package.write_all(picture).unwrap();
    }
    if padding > 0 {
        // Stored, so the padding really is on disk: a deflated entry would leave a small
        // file, and reading it whole would cost no more for the padded package than the tiny.
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        package.start_file("assets/padding.bin", stored).unwrap();
        let chunk = [0u8; 1024 * 1024];
        for _ in 0..padding / chunk.len() {
            package.write_all(&chunk).unwrap();
        }
    }
    package.finish().unwrap();
}
// The appearance seed at startup: one small session file read for its `appearance` node
// alone, against the same read on a missing file (no seed). This prices the seed's own
// cost only; it cannot measure the portal wait the seed replaces, which lives in Rune
// behind a process-wide once (the first answer's 100 ms bound) no in-process test can
// re-arm. That saving needs the subprocess check in the fix's commit body: time to first
// frame with and without a seeded appearance while the portal is slow to answer.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_appearance_seed() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::session::FILE);
    std::fs::write(
        &path,
        format!(
            "folder \"{}\"\ncolumns kind=150.0 size=92.0 date=158.0\n\
             pane 200.0\nsidebar-width 240.0\ninspector-width 300.0\n\
             sidebar-open #true\nappearance dark=#true reduced-motion=#false\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let missing = dir.path().join("missing.kdl");
    assert_eq!(
        crate::session::appearance_seed_at(&path),
        Some(rune::Appearance {
            dark: Some(true),
            reduced_motion: false,
        }),
        "the fixture seeds the appearance it names"
    );
    for _ in 0..CALLS {
        black_box(crate::session::appearance_seed_at(&path));
        black_box(crate::session::appearance_seed_at(&missing));
    }
    let mut seeded = Vec::with_capacity(21);
    let mut baseline = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(crate::session::appearance_seed_at(&path));
        }
        seeded.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(crate::session::appearance_seed_at(&missing));
        }
        baseline.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let seeded_ms = median_ms(&mut seeded);
    let baseline_ms = median_ms(&mut baseline);
    eprintln!(
        "perf_appearance_seed appearance_seed_at: median {seeded_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); missing-file baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        seeded_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64
    );
}
