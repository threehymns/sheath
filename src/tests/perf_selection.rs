//! The selection-stats scans behind every view build: with two rows chosen near the end of a
//! 20,000-row folder, the path-bar phrase and the selection inspector each summed folders and
//! file bytes over all shown rows, three or four passes a frame, though nothing had changed.
//! Times the phrase alone (100 calls) and whole invalidated frames with the inspector open,
//! selection untouched between builds — the terminal-streaming case that paid it continuously.
//!
//! ```sh
//! cargo test --release perf_selection_stats -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::hint::black_box;
use std::time::Instant;

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore]
fn perf_selection_stats() {
    let dir = long_folder(20_000);
    let mut rt = runtime(app(&dir));
    rt.state.inspector.set_open(true);
    rt.frame(0.0);
    let shown = rt.state.listing.len();
    assert_eq!(shown, 20_000, "the whole folder is on screen");
    let ids: Vec<String> = (shown - 2..shown)
        .filter_map(|i| rt.state.listing.row_id(i).map(str::to_owned))
        .collect();
    assert_eq!(ids.len(), 2, "the two rows nearest the end");
    for id in &ids {
        rt.state.listing.toggle(id);
    }
    for _ in 0..10 {
        rt.frame(0.25);
    }
    assert_eq!(rt.state.selection_len(), 2);
    assert_eq!(rt.state.selection_folders(), 0);
    assert_eq!(
        rt.state.selection_size(),
        2,
        "each fixture file is one byte"
    );
    assert_eq!(
        rt.state.phrase_for_count(),
        "2 of 20000 selected · 2 B",
        "two chosen files take the size suffix the timed phrase must keep"
    );

    for _ in 0..10 {
        black_box(rt.state.phrase_for_count());
    }
    let mut phrase = Vec::with_capacity(15);
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..100 {
            black_box(rt.state.phrase_for_count());
        }
        phrase.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let phrase_ms = median(&mut phrase);
    println!(
        "perf_selection_stats phrase x100 20000: {phrase_ms:.3} ms per 100 calls (median of 15)"
    );
    println!("perf_selection_stats phrase_x100 MEDIAN_MS {phrase_ms:.3}");

    for _ in 0..20 {
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    }
    let mut frames = Vec::with_capacity(120);
    for _ in 0..120 {
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        frames.push(at.elapsed().as_secs_f64() * 1e3);
    }
    frames.sort_by(f64::total_cmp);
    let median_ms = frames[frames.len() / 2];
    let p95_ms = frames[(frames.len() as f64 * 0.95) as usize];
    let mean_ms = frames.iter().sum::<f64>() / frames.len() as f64;
    println!(
        "perf_selection_stats invalidate-frames 20000: {median_ms:.3} ms median, \
         {p95_ms:.3} ms p95, {mean_ms:.3} ms mean (inspector open, 2 selected)"
    );
    println!("perf_selection_stats invalidate_frames MEDIAN_MS {median_ms:.3}");
    assert_eq!(rt.state.selection_len(), 2, "frames alone change nothing");
}
