//! Resting-drag benchmarks, ignored by default: the per-poll aim check in `follow_drag`
//! and the first-selected read in `drag_preview`, timed at 20,000 rows in the shape of
//! `perf_drop_row_stale` and `perf_resolve_transfer_first` in `perf.rs`.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_follow_drag_resting perf_drag_preview_first -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::{App, Entry};
use rune::{Mods, Runtime};
use std::hint::black_box;
use std::time::Instant;
use tempfile::TempDir;

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn list_runtime(count: usize) -> (TempDir, Runtime<App>) {
    let dir = long_folder(count);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = true;
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    (dir, rt)
}

// A pointer press on a row name, left held: the file drag exists but is not travelling,
// which is all `follow_drag` and `drag_preview` read. The caller rewrites the drag's
// public row fields to stage the aim it times.
fn pressed_drag(rt: &mut Runtime<App>) {
    let (x, y) = name_point(rt, "f:file00.txt");
    rt.pointer_down(x, y);
    rt.frame(0.05);
}

// `follow_drag` runs on every poll while a drag is held: at rest (pointer and scroll
// unchanged) it re-asked whether the aimed folder still stands by scanning the whole
// listing, every poll. The aim is staged on the last of 20k rows with the cached index at
// 0, so each resting poll scans all 20k on the unfixed code; the last row is forced to a
// folder so the aim stands and the scan repeats.
#[test]
#[ignore]
fn perf_follow_drag_resting() {
    let (_dir, mut rt) = list_runtime(20_000);
    pressed_drag(&mut rt);
    // Record the resting aim (`aim_pointer`/`aim_scroll`) before staging ours: this call
    // takes the moved branch once and records them, so every call below rests.
    rt.state.follow_drag(Mods::default());
    let mut rows: Vec<Entry> = (0..rt.state.listing.len())
        .map(|i| {
            let entry = rt.state.listing.row(i).expect("a shown row");
            let mut row = Entry::fixture(&entry.name, entry.is_dir);
            row.path = entry.path.clone();
            row
        })
        .collect();
    let last = rows.len() - 1;
    rows[last].is_dir = true;
    let path = rows[last].path.clone();
    rt.state.listing.adopt(rows);
    let drag = rt
        .state
        .file_drag
        .as_mut()
        .expect("the press starts a drag");
    drag.row = Some(0);
    drag.row_path = Some(path.clone());
    drag.dragging = true;
    for _ in 0..10 {
        rt.state.follow_drag(Mods::default());
    }
    assert_eq!(
        rt.state
            .file_drag
            .as_ref()
            .expect("the drag stands")
            .row_path
            .as_deref(),
        Some(path.as_path()),
        "the aimed folder at the last row stands through resting polls"
    );
    let mut samples = Vec::new();
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..1_000 {
            rt.state.follow_drag(Mods::default());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "follow_drag resting, 20000 rows: {:.3} ms per 1000 calls (median of 15)",
        median(&mut samples)
    );
}

// `drag_preview` runs on every view build while dragging: it only needs the first
// selected row's name and kind for the badge. With all 20k rows selected, collecting
// every selected id just to take the first — then finding that row again by id — shows
// up in full.
#[test]
#[ignore]
fn perf_drag_preview_first() {
    let (_dir, mut rt) = list_runtime(20_000);
    pressed_drag(&mut rt);
    rt.state.listing.select_all();
    let drag = rt
        .state
        .file_drag
        .as_mut()
        .expect("the press starts a drag");
    drag.dragging = true;
    for _ in 0..10 {
        black_box(rt.state.drag_preview());
    }
    assert!(rt.state.drag_preview().is_some(), "the drag preview stands");
    let mut samples = Vec::new();
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..1_000 {
            black_box(rt.state.drag_preview());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "drag_preview first selected, 20000 rows: {:.3} ms per 1000 calls (median of 15)",
        median(&mut samples)
    );
}
