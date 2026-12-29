//! The pane's real image path, as a benchmark: `picture()` diffs the frame against the image it
//! last handed over, so a one-row change is what a keystroke echo costs before the view sees it.

use std::hint::black_box;
use std::time::Instant;

use crate::grid::{Frame, Line, Pen, Run};
use crate::raster::{Palette, picture};

/// A palette of its own, so the benchmark does not depend on a theme.
fn palette() -> Palette {
    Palette {
        bg: [0; 3],
        selection: [255; 3],
        search: [255; 3],
    }
}

/// A screen of plain text, one run per row: what a prompt and a build log leave behind.
fn screen(rows: u16, cols: u16) -> Frame {
    let mut frame = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    for row in 0..rows {
        let text: String =
            format!("{row:>4} the quick brown fox jumps over the lazy dog, compiling")
                .chars()
                .take(cols as usize)
                .collect();
        frame.lines.push(Line {
            runs: vec![Run {
                start: 0,
                end: text.len(),
                cols: (0, cols),
                pen: Pen::default(),
            }],
            text,
            ..Line::default()
        });
    }
    frame
}

/// A video frame: a full-pane placement whose pixels are new, which is what the demo
/// sends through the kitty graphics protocol. Every iteration is a whole compose of the image
/// over the grid, so this is the cost that decides whether the video can run at the display's
/// rate. Run with `cargo test --release perf_texture_video -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_texture_video() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let (cols, rows) = (90u16, 24u16);
    let (source_w, source_h) = (660u32, 372u32);
    let mut frame = Frame {
        cols,
        rows,
        ..Frame::default()
    };
    for row in 0..rows {
        let text: String = format!("{row:>4} the quick brown fox jumps over the lazy dog")
            .chars()
            .take(cols as usize)
            .collect();
        frame.lines.push(Line {
            runs: vec![Run {
                start: 0,
                end: text.len(),
                cols: (0, cols),
                pen: Pen::default(),
            }],
            text,
            ..Line::default()
        });
    }
    let pixels = |tint: u8| {
        Arc::new(ImagePixels {
            width: source_w,
            height: source_h,
            rgba: (0..source_w * source_h)
                .flat_map(|at| {
                    let x = (at % source_w) as u8;
                    let y = (at / source_w) as u8;
                    [x, y, tint, 255]
                })
                .collect(),
        })
    };
    frame.images.push(Placement {
        image: 1,
        data: pixels(0),
        layer: ImageLayer::BelowText,
        z: 0,
        x: 0.0,
        y: 0.0,
        w: 720.0,
        h: 384.0,
        source: [0, 0, source_w, source_h],
    });
    let image = picture(&frame, 8.0, 16.0, 2.0, palette()).expect("an image");
    let (width, height) = image.size();
    let mut samples = Vec::new();
    for tint in 0..60u8 {
        frame.images[0].data = pixels(tint);
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 8.0, 16.0, 2.0, palette()));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "video frame {cols}x{rows} at 2x, {}x{} px: median {:.1} ms, p95 {:.1} ms",
        source_w,
        source_h,
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize]
    );
    println!(
        "  {}x{} device pixels, {:.1} MiB image",
        width,
        height,
        f64::from(width * height * 4) / (1024.0 * 1024.0)
    );
    // Where that goes: the same grid with no placement (rows alone), the placement over blank
    // rows (the scaler alone), and the placement unchanged while one row changes (the path a
    // video that keeps its pixels takes).
    let stage = |label: &str, frame: &mut Frame, times: usize, fresh: bool| {
        let mut samples = Vec::new();
        for index in 0..times {
            if fresh && let Some(placement) = frame.images.first_mut() {
                placement.data = pixels(index as u8);
            }
            if let Some(line) = frame.lines.last_mut() {
                let text = format!("{index:>4} the quick brown fox jumps");
                if let Some(run) = line.runs.first_mut() {
                    run.end = text.len();
                }
                line.text = text;
            }
            frame.generation = frame.generation.wrapping_add(1);
            let at = Instant::now();
            black_box(picture(frame, 8.0, 16.0, 2.0, palette()));
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        println!("  {label}: median {:.1} ms", samples[samples.len() / 2]);
    };
    let placement = frame.images.pop().expect("the benchmark placed one image");
    let text = std::mem::take(&mut frame.lines);
    stage("rows alone", &mut frame, 40, false);
    frame.images.push(Placement {
        data: Arc::clone(&placement.data),
        ..placement.clone()
    });
    frame.lines = (0..rows).map(|_| Line::default()).collect();
    stage("scaler, blank rows, new image", &mut frame, 40, true);
    frame.lines = text;
    stage("scaler and rows, new image", &mut frame, 40, true);
    stage("image kept, one row changed", &mut frame, 40, false);
    // The scaler on its own, out of `picture()`: one placement over the whole canvas.
    use super::image::{Canvas, paint_image};
    let canvas = Canvas {
        width,
        height,
        scale: 2.0,
        line_px: 32,
    };
    let mut dst = vec![0u8; (width * height * 4) as usize];
    let mut samples = Vec::new();
    for _ in 0..20 {
        dst.fill(0);
        let at = Instant::now();
        paint_image(&mut dst, canvas, &placement, [0; 3], (0, height as i32));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "  scaler alone, {}x{} px: median {:.1} ms",
        width,
        height,
        samples[samples.len() / 2]
    );
}

/// A keystroke's echo: one row rewritten on a screen that is otherwise the same.
/// Run with `cargo test --release -p rune-tty perf_texture_picture -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_texture_picture() {
    let (cols, rows) = (140u16, 14u16);
    let mut frame = screen(rows, cols);
    // The first picture composes the whole grid; every one after it diffs against this image.
    let image = picture(&frame, 7.6, 16.5, 2.0, palette()).expect("an image");
    let (width, height) = image.size();
    let mut samples = Vec::new();
    for index in 0..200 {
        let last = frame.lines.len() - 1;
        frame.lines[last].text = format!("{index:>4} compiled sheath in 1.2s");
        frame.lines[last].runs[0].end = frame.lines[last].text.len();
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "picture {cols}x{rows} at 2x, one row changed: median {:.3} ms, p95 {:.3} ms ({:.1} MiB image)",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
        f64::from(width * height * 4) / (1024.0 * 1024.0)
    );
    // A scroll: every row moves up one band and a line enters at the bottom, which is what the
    // wheel costs once per line it crosses and what a line of a program's output costs.
    let mut scrolled = Vec::new();
    for index in 0..200 {
        frame.lines.remove(0);
        let text = format!("{index:>4} compiled sheath in 1.2s");
        frame.lines.push(Line {
            runs: vec![Run {
                start: 0,
                end: text.len(),
                cols: (0, cols),
                pen: Pen::default(),
            }],
            text,
            ..Line::default()
        });
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        scrolled.push(at.elapsed().as_secs_f64() * 1e3);
    }
    scrolled.sort_by(f64::total_cmp);
    println!(
        "picture {cols}x{rows} at 2x, scrolled one row: median {:.3} ms, p95 {:.3} ms",
        scrolled[scrolled.len() / 2],
        scrolled[(scrolled.len() as f64 * 0.95) as usize]
    );
    // The copy the image hands the runtime, on its own: the pixels are kept between frames to
    // diff against, so a repaint copies the whole image into the `Pixels`.
    let len = (width * height * 4) as usize;
    let mut copy = Vec::new();
    let source = vec![0u8; len];
    for _ in 0..200 {
        let at = Instant::now();
        black_box(source.clone());
        copy.push(at.elapsed().as_secs_f64() * 1e3);
    }
    copy.sort_by(f64::total_cmp);
    println!(
        "image copy {:.1} MiB: median {:.3} ms",
        len as f64 / (1024.0 * 1024.0),
        copy[copy.len() / 2]
    );
    // The fullscreened grid: the same one-row echo at 274x72, where the whole image the copy
    // hands the runtime is tens of MiB and the band being repainted is one row of it.
    let (cols, rows) = (274u16, 72u16);
    let mut frame = screen(rows, cols);
    let image = picture(&frame, 7.6, 16.5, 2.0, palette()).expect("an image");
    let (width, height) = image.size();
    for index in 0..20 {
        let last = frame.lines.len() - 1;
        frame.lines[last].text = format!("{index:>4} compiled sheath in 1.2s");
        frame.lines[last].runs[0].end = frame.lines[last].text.len();
        frame.generation = frame.generation.wrapping_add(1);
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
    }
    let mut samples = Vec::new();
    for index in 0..200 {
        let last = frame.lines.len() - 1;
        frame.lines[last].text = format!("{index:>4} compiled sheath in 1.2s");
        frame.lines[last].runs[0].end = frame.lines[last].text.len();
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "picture {cols}x{rows} at 2x, one row changed: median {:.3} ms, p95 {:.3} ms ({:.1} MiB image)",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
        f64::from(width * height * 4) / (1024.0 * 1024.0)
    );
    // The fullscreened scroll: one row entering at the bottom, to price a stepped frame at
    // the size where the whole image is tens of MiB. The band print is the entering row's
    // bytes beside the whole image's, for scale.
    let mut scrolled = Vec::new();
    for index in 0..200 {
        frame.lines.remove(0);
        let text = format!("{index:>4} compiled sheath in 1.2s");
        frame.lines.push(Line {
            runs: vec![Run {
                start: 0,
                end: text.len(),
                cols: (0, cols),
                pen: Pen::default(),
            }],
            text,
            ..Line::default()
        });
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        scrolled.push(at.elapsed().as_secs_f64() * 1e3);
    }
    scrolled.sort_by(f64::total_cmp);
    let band = width * (height / (u32::from(rows) + 2)) * 4;
    println!(
        "picture {cols}x{rows} at 2x, scrolled one row: median {:.3} ms, p95 {:.3} ms ({:.1} MiB image, {:.2} MiB one band)",
        scrolled[scrolled.len() / 2],
        scrolled[(scrolled.len() as f64 * 0.95) as usize],
        f64::from(width * height * 4) / (1024.0 * 1024.0),
        f64::from(band) / (1024.0 * 1024.0)
    );
}

/// A tiny kitty placement changing on a large, otherwise unchanged grid: a sprite move or one
/// video frame. The control carries the same image `Arc` every iteration; the fresh arm builds
/// a new `Arc` of the same tiny pixels each iteration, with the text untouched either way.
/// Run with `cargo test --release -p rune-tty perf_small_placement_change -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_small_placement_change() {
    use crate::grid::{ImageLayer, ImagePixels, Placement};
    use std::sync::Arc;

    let (cols, rows) = (200u16, 50u16);
    let tiny = |tint: u8| {
        Arc::new(ImagePixels {
            width: 16,
            height: 32,
            rgba: (0..16 * 32)
                .flat_map(|at| [at as u8, tint, (at * 3) as u8, 255])
                .collect(),
        })
    };
    let placement = |data| Placement {
        image: 1,
        data,
        layer: ImageLayer::BelowText,
        z: 0,
        x: 8.0 * 100.0,
        y: 16.0 * 25.0,
        w: 8.0,
        h: 16.0,
        source: [0, 0, 16, 32],
    };
    let mut frame = screen(rows, cols);
    frame.images.push(placement(tiny(0)));
    let image = picture(&frame, 8.0, 16.0, 2.0, palette()).expect("an image");
    let (width, height) = image.size();

    let median = |label: &str, samples: &mut [f64]| {
        samples.sort_by(f64::total_cmp);
        println!(
            "  {label}: median {:.3} ms, p95 {:.3} ms",
            samples[samples.len() / 2],
            samples[(samples.len() as f64 * 0.95) as usize]
        );
    };

    // Control: the same placement every frame, the generation still bumped so the diff runs.
    let mut control = Vec::new();
    for _ in 0..120 {
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 8.0, 16.0, 2.0, palette()));
        control.push(at.elapsed().as_secs_f64() * 1e3);
    }
    // Fresh: a new image `Arc` (one new video frame) at the same place, text unchanged.
    let mut fresh = Vec::new();
    for tint in 0..120u8 {
        frame.images[0] = placement(tiny(tint));
        frame.generation = frame.generation.wrapping_add(1);
        let at = Instant::now();
        black_box(picture(&frame, 8.0, 16.0, 2.0, palette()));
        fresh.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "small placement change {cols}x{rows} at 2x, {width}x{height} px, {:.1} MiB image",
        f64::from(width * height * 4) / (1024.0 * 1024.0)
    );
    median("same Arc control", &mut control);
    median("fresh Arc each frame", &mut fresh);
}

/// Cold multi-codepoint clusters: every frame carries clusters no frame before it had
/// (a letter with two combining marks, every eighth a skin-tone ZWJ emoji sequence), so
/// each one shapes from scratch; the warm loop then toggles one cached ASCII cell to
/// repaint a single band whose other clusters all hit the caches. Run with
/// `cargo test --release perf_atlas_cold_clusters -- --ignored --nocapture`.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_atlas_cold_clusters() {
    use super::atlas_cache_sizes_for_test;

    const EMOJI: [&str; 12] = [
        "👍", "👋", "🙏", "💪", "👌", "👏", "🙌", "🤏", "🫶", "🤲", "👐", "🖖",
    ];
    // One distinct cluster per index: combining marks U+0300..=U+036F over a letter, or a
    // skin-tone ZWJ emoji sequence every eighth index.
    let cluster = |n: usize| -> String {
        if n % 8 == 7 {
            let m = n / 8;
            let tone = |slot: usize| char::from_u32(0x1f3fb + (slot % 5) as u32).unwrap();
            format!(
                "{}{}\u{200d}{}{}",
                EMOJI[m % EMOJI.len()],
                tone(m / EMOJI.len()),
                EMOJI[(m / (EMOJI.len() * 5)) % EMOJI.len()],
                tone(m / (EMOJI.len() * 5 * EMOJI.len())),
            )
        } else {
            let mark = |slot: usize| char::from_u32(0x300 + (slot % 0x70) as u32).unwrap();
            format!(
                "{}{}{}",
                char::from_u32(u32::from(b'a') + (n % 26) as u32).unwrap(),
                mark(n / 26),
                mark(n / (26 * 0x70)),
            )
        }
    };
    let (cols, rows) = (72u16, 12u16);
    let per_frame = usize::from(cols) * usize::from(rows);
    let build = |seed: usize| {
        let mut frame = Frame {
            cols,
            rows,
            ..Frame::default()
        };
        for row in 0..rows {
            let mut text = String::new();
            for col in 0..cols {
                text.push_str(&cluster(
                    seed * per_frame + usize::from(row) * usize::from(cols) + usize::from(col),
                ));
            }
            frame.lines.push(Line {
                runs: vec![Run {
                    start: 0,
                    end: text.len(),
                    cols: (0, cols),
                    pen: Pen::default(),
                }],
                text,
                ..Line::default()
            });
        }
        frame
    };
    let median = |samples: &mut Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };

    let frames = 40usize;
    let mut cold = Vec::new();
    let mut frame = Frame::default();
    for seed in 0..frames {
        frame = build(seed);
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        cold.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let cold_ms = median(&mut cold);
    let (slots, shapes, placed, images) = atlas_cache_sizes_for_test();
    let distinct = frames * per_frame;
    println!(
        "cold clusters: median {cold_ms:.3} ms/frame ({:.5} ms/cluster), frames={frames} clusters/frame={per_frame} distinct={distinct}",
        cold_ms / per_frame as f64
    );
    println!(
        "atlas after cold: slots={slots} shapes={shapes} placed={placed} images={images} distinct_clusters={distinct}"
    );

    // Warm: toggling the first cell repaints only the first band, whose remaining clusters
    // are all cache hits.
    let tail: String = frame.lines[0].text.chars().skip(3).collect();
    let mut warm = Vec::new();
    for index in 0..200 {
        let toggle = if index % 2 == 0 { 'x' } else { 'y' };
        frame.lines[0].text = format!("{toggle}{tail}");
        frame.lines[0].runs[0].end = frame.lines[0].text.len();
        let at = Instant::now();
        black_box(picture(&frame, 7.6, 16.5, 2.0, palette()));
        warm.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let warm_ms = median(&mut warm);
    println!(
        "warm clusters: median {warm_ms:.3} ms/frame ({:.5} ms/cluster), clusters/frame={cols}",
        warm_ms / f64::from(cols)
    );
    let (slots, shapes, placed, images) = atlas_cache_sizes_for_test();
    println!("atlas after warm: slots={slots} shapes={shapes} placed={placed} images={images}");
}
