//! The compose loop at a fullscreened grid, timed by hand.

use super::palette;
use crate::grid::{Frame, Line, Pen, Run};
use crate::raster::Raster;

/// The compose loop at a fullscreened grid, for before/after numbers. Run with
/// `cargo test --release perf_texture_compose -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_texture_compose() {
    use std::hint::black_box;
    use std::time::Instant;

    let (cols, rows) = (274u16, 72u16);
    let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
    let mut frame = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    for row in 0..rows {
        let text: String = format!("{row:>4} {}", body.repeat(16))
            .chars()
            .take(cols as usize)
            .collect();
        let mut line = Line {
            text,
            ..Line::default()
        };
        line.runs.push(Run {
            start: 0,
            end: 4,
            cols: (0, 4),
            pen: Pen {
                bold: true,
                ..Pen::default()
            },
        });
        line.runs.push(Run {
            start: 5,
            end: line.text.len(),
            cols: (5, cols),
            pen: Pen::default(),
        });
        frame.lines.push(line);
    }
    frame.cursor = Some((6, rows - 1));
    let mut raster = Raster::new();
    let mut samples = Vec::new();
    let mut bytes = 0;
    for _ in 0..20 {
        let at = Instant::now();
        let image = raster
            .compose(&frame, 7.6, 16.5, 2.0, palette())
            .expect("an image");
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        bytes = image.2.len();
        black_box(image);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "texture compose {cols}x{rows} at 2x: median {:.1} ms, p95 {:.1} ms",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize]
    );
    let mut allocate = Vec::new();
    for _ in 0..20 {
        let at = Instant::now();
        black_box(vec![0u8; bytes]);
        allocate.push(at.elapsed().as_secs_f64() * 1e3);
    }
    allocate.sort_by(f64::total_cmp);
    println!(
        "texture allocate {} MiB: median {:.1} ms",
        bytes / (1024 * 1024),
        allocate[allocate.len() / 2]
    );
    let blank = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    let mut background = Vec::new();
    for _ in 0..20 {
        let at = Instant::now();
        black_box(
            raster
                .compose(&blank, 7.6, 16.5, 2.0, palette())
                .expect("an image"),
        );
        background.push(at.elapsed().as_secs_f64() * 1e3);
    }
    background.sort_by(f64::total_cmp);
    println!(
        "texture empty grid: median {:.1} ms (text and fills cost {:.1} ms)",
        background[background.len() / 2],
        samples[samples.len() / 2] - background[background.len() / 2]
    );
    for (label, scale) in [("1x", 1.0), ("1.5x", 1.5)] {
        let mut scaled = Vec::new();
        for _ in 0..20 {
            let at = Instant::now();
            black_box(
                raster
                    .compose(&frame, 7.6, 16.5, scale, palette())
                    .expect("an image"),
            );
            scaled.push(at.elapsed().as_secs_f64() * 1e3);
        }
        scaled.sort_by(f64::total_cmp);
        println!(
            "texture compose {cols}x{rows} at {label}: median {:.1} ms",
            scaled[scaled.len() / 2]
        );
    }
    println!(
        "texture workers: {:?}",
        std::thread::available_parallelism()
    );
}

/// Preloading one screen at forty sizes, for before/after numbers on how much of the atlas a
/// font-size, DPR or display-scale transition leaves behind. A window drag-resize is not one:
/// it changes only the rect, hence cols and rows, and leaves the cell size unchanged. Run with
/// `cargo test --release -p rune-tty perf_atlas_many_sizes -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_atlas_many_sizes() {
    use std::hint::black_box;
    use std::time::Instant;

    use crate::raster::atlas::Atlas;

    let (cols, rows) = (80u16, 24u16);
    let body = "the quick brown fox jumps over the lazy dog 0123456789 café 👍🏽 ";
    let mut frame = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    for _ in 0..rows {
        let text: String = body.repeat(4).chars().take(cols as usize).collect();
        let mut line = Line {
            text,
            ..Line::default()
        };
        line.runs.push(Run {
            start: 0,
            end: 4,
            cols: (0, 4),
            pen: Pen {
                bold: true,
                ..Pen::default()
            },
        });
        line.runs.push(Run {
            start: 4,
            end: line.text.len(),
            cols: (4, cols),
            pen: Pen::default(),
        });
        frame.lines.push(line);
    }
    let bands: Vec<usize> = (0..usize::from(rows) + 2).collect();
    let sizes: Vec<u32> = (8..48).collect();
    let mut samples = Vec::new();
    let mut sizes_at_end = (0, 0, 0, 0, 0, 0, 0);
    for _ in 0..5 {
        let mut atlas = Atlas::new();
        let at = Instant::now();
        for &size in &sizes {
            atlas.preload(&frame, size, &bands);
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        sizes_at_end = atlas.cache_sizes();
        black_box(&atlas);
    }
    samples.sort_by(f64::total_cmp);
    let (live, len, images, placed, ascii_sets, drawn, pixel_bytes) = sizes_at_end;
    println!(
        "atlas many sizes: median {:.3} ms, slots_live={} slots_len={} images={} placed={} ascii_sets={} drawn={} pixel_bytes={}",
        samples[samples.len() / 2],
        live,
        len,
        images,
        placed,
        ascii_sets,
        drawn,
        pixel_bytes
    );
}

/// The first emoji lookup a fresh process makes after `start()`, timed while the font
/// generation is still zero: the blocking call `Atlas::new` made during the first picture.
/// The face `OnceLock` is one-shot, so only the first call in a fresh test process measures
/// the walk — run alone by exact name with `--test-threads=1`, as the CI bench step does;
/// any later call reads the cache. The atlas time after it is warm (the emoji face is
/// settled by then on the blocking path) and is context only. Run with
/// `cargo test --release -p rune-tty perf_emoji_face_first -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_emoji_face_first() {
    use std::hint::black_box;
    use std::time::Instant;

    use crate::raster::atlas::Atlas;

    crate::fonts::start(None);
    let generation_before = crate::fonts::generation();
    let at = Instant::now();
    let face = black_box(crate::fonts::emoji_face());
    let emoji_ms = at.elapsed().as_secs_f64() * 1e3;
    let generation_after_emoji = crate::fonts::generation();
    let at = Instant::now();
    let atlas = Atlas::new();
    black_box(&atlas);
    let atlas_ms = at.elapsed().as_secs_f64() * 1e3;
    println!(
        "perf_emoji_face_first emoji_face_first_ms={emoji_ms:.3} present={} \
         generation_before={generation_before} generation_after_emoji={generation_after_emoji} \
         atlas_new_after_ms={atlas_ms:.3} generation_after_atlas={}",
        face.is_some(),
        crate::fonts::generation()
    );
}
