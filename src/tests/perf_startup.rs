//! Startup stat benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, and loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder).
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_apk_icon_seek -- --ignored --nocapture --test-threads=1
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
    );
}
