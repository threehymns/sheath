//! Startup benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), reading the
//! keybinds from an empty document over the defaults, and a frame poll whose terminal pane
//! is closed with no shell behind it. The font walk `spec()` used to start at launch is
//! timed in rune-tty's own `perf_fonts_startup` test binary instead, so its process-wide
//! generation cannot be landed by another test first.
//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder). The rules-parse
//! bench times parsing a document of `~/` path rules against its absolute-path equivalent, so
//! the repeated home resolution inside one parse is the gap between the two medians.
//! before the first frame: whether the saved folder is gone, settling a picker request's start
//! folder, and loading the sidebar places from a missing file (so every home-anchored builtin
//! resolves its folder).
//! from a missing file (so every home-anchored builtin resolves its folder), and the first
//! thumbnail pass in the grid before the viewport has been sized.
//! keybinds from an empty document over the defaults, and the stall log append a slow
//! frame used to pay inline. The later startup benches live in `perf_startup_b.rs`, and
//! the font walk `spec()` used to start at launch is timed in rune-tty's own
//! `perf_fonts_startup` test binary instead, so its process-wide generation cannot be
//! landed by another test first.
//! from a missing file (so every home-anchored builtin resolves its folder), and reading a
//! folder's rows on the scan worker.
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), and sorting a
//! freshly read folder's rows at landing.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_keybinds_read -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_stall_log_write -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_closed_pane_poll -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_rules_parse_home -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_session_remember -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_config_watch_open -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_pick_saved_folder -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_apk_icon_seek -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_sort_rows_index -- --ignored --nocapture --test-threads=1
//! ```

use crate::keybinds::Action;
//! cargo test --release perf_grid_thumb_startup -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::Layout;
//! cargo test --release perf_entry_read -- --ignored --nocapture --test-threads=1
//! ```

use crate::app::Entry;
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

// The saved-folder check a picker with its own start used to pay at startup: opening in pick
// mode handed `dropped_folder` no known answer (`None`), so it statted the browser's saved
// folder synchronously before the first frame — but only to decide whether a “saved folder
// is gone” notice should show in a dialog that opens where its request says, never where the
// browser was left. `Some(true)` is the no-stat shape: the answer is already known, so the
// filter short-circuits and nothing is statted. The gap between the two medians is the one
// stat per launch the pick-mode skip removes.
//
// Stat trace around it, before the pick-mode skips: `pick::request` settles a picker's own
// start through `nearest_folder` — one stat of the start, a second stat of that same path
// entering the loop, then one per ancestor until one survives (`app/pick/mod.rs
// settle_start`) — and `App::new` then called `start_location` unconditionally: zero stats
// when no bare command-line word names a place (`paths::start_arg` returns first), otherwise
// one `metadata` whose folder and selected file a pick carrying its own start discards.
// `nearest_folder` itself is needed (the picker's start must exist); the wasted work beside
// it was that `start_location` stat and this check's stat of a folder the picker never opens.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_saved_folder() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    let mut session = Session::at(dir.path().join(crate::session::FILE));
    session.remember(&gone);
    let loaded = Session::at(dir.path().join(crate::session::FILE));
    assert_eq!(
        loaded.dropped_folder(dir.path(), None),
        Some(gone.as_path()),
        "with no known answer the check stats the gone saved folder and reports it"
    );
    assert_eq!(
        loaded.dropped_folder(dir.path(), Some(true)),
        None,
        "with the answer already known the check stats nothing and reports nothing"
    );
    assert!(
        !crate::vfs::is_dir(&gone),
        "the saved folder really is gone"
    );
    for _ in 0..CALLS {
        black_box(loaded.dropped_folder(dir.path(), None));
        black_box(loaded.dropped_folder(dir.path(), Some(true)));
    }
    let mut stat = Vec::with_capacity(21);
    let mut known = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(loaded.dropped_folder(dir.path(), None));
        }
        stat.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(loaded.dropped_folder(dir.path(), Some(true)));
        }
        known.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let stat_ms = median_ms(&mut stat);
    let known_ms = median_ms(&mut known);
    eprintln!(
        "perf_pick_saved_folder dropped_folder: median {stat_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call) sync-stat (`None`); known answer (`Some(true)`): median {known_ms:.3} \
         ms per {CALLS} calls ({:.0} ns/call)",
        stat_ms * 1e6 / CALLS as f64,
        known_ms * 1e6 / CALLS as f64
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

// An APK is mostly not its icon: the decode needs only the manifest, the resource table
// and the icon entries, so the padded package should cost what the tiny one does. Reading
// the package whole made the padded median grow with the padding instead; seeking to the
// entries leaves it flat. The picture is the same either way -- the densest launcher icon,
// decoded at the thumbnail size -- so only the file size differs between the two medians.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_apk_icon_seek() {
    const PADDING: usize = 64 * 1024 * 1024;
    let dir = tempfile::tempdir().unwrap();
    let tiny = dir.path().join("tiny.apk");
    let padded = dir.path().join("padded.apk");
    write_bench_apk(&tiny, 0);
    write_bench_apk(&padded, PADDING);
    let tiny_bytes = std::fs::metadata(&tiny).unwrap().len();
    let padded_bytes = std::fs::metadata(&padded).unwrap().len();
    assert!(
        tiny_bytes < PADDING as u64,
        "the tiny package really is tiny: {tiny_bytes} bytes"
    );
    assert!(
        padded_bytes >= PADDING as u64,
        "the stored padding really is on disk: {padded_bytes} bytes"
    );
    let median_decode = |path: &std::path::Path| -> f64 {
        let warmup = crate::app::preview::bench_decode(path, 96).unwrap();
        assert_eq!(
            (warmup.0, warmup.1),
            (96, 96),
            "the densest launcher icon is the picture"
        );
        assert_eq!(warmup.2.len(), 96 * 96 * 4, "decoded at the thumbnail size");
        black_box(&warmup);
        let mut samples = Vec::with_capacity(21);
        for _ in 0..21 {
            let at = Instant::now();
            let decoded = crate::app::preview::bench_decode(path, 96).unwrap();
            samples.push(at.elapsed().as_secs_f64() * 1e3);
            black_box(&decoded);
        }
        median_ms(&mut samples)
    };
    let tiny_ms = median_decode(&tiny);
    let padded_ms = median_decode(&padded);
    eprintln!(
        "perf_apk_icon_seek bench_decode(apk, 96): median {tiny_ms:.3} ms tiny ({tiny_bytes} bytes), \
         {padded_ms:.3} ms padded +{} MiB stored ({padded_bytes} bytes), {:.1}x",
        PADDING / 1024 / 1024,
        padded_ms / tiny_ms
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
