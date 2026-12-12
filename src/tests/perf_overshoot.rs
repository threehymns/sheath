//! Bounce-back bench: a pull past the top of a 20,000-row list and the spring that brings it
//! back, counting the view rebuilds (`Runtime::stats.rebuilds`, the commits that ran the view
//! function) each spring frame costs. Before the overshoot moved through a live offset, every
//! spring frame rebuilt the whole view to bake in the new static content offset; after it, the
//! spring paints shifted and rebuilds nothing. Frame times are reported alongside the counts.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_bounce_spring -- --ignored --nocapture --test-threads=1
//! ```

use std::time::Instant;

use rune::{Runtime, WheelEvent};

use super::helpers::*;
use crate::app::App;

fn row_top(rt: &Runtime<App>) -> f32 {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("f:file00.txt"))
        .expect("the first row is on screen")
        .rect[1]
}

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_bounce_spring() {
    let dir = long_folder(20_000);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = true;
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    // Settle idle frames so no landing owes a rebuild inside a counted spring.
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.overshoot("files-table"),
        0.0,
        "the bench starts at rest"
    );
    let rest_top = row_top(&rt);
    let (x, y) = rt.find("files-table").expect("the list is on screen");

    let mut rebuild_counts: Vec<u64> = Vec::new();
    let mut all_ms: Vec<f64> = Vec::new();
    for rep in 0..5 {
        assert_eq!(
            rt.state.overshoot("files-table"),
            0.0,
            "rep {rep} starts at rest"
        );
        let rebuilds_before = rt.stats.rebuilds;
        rt.wheel_event(WheelEvent::new(0.0, 160.0).at(x, y));
        let mut times: Vec<f64> = Vec::new();
        let mut saw_pull = false;
        for _ in 0..120 {
            let at = Instant::now();
            rt.frame(1.0 / 60.0);
            times.push(at.elapsed().as_secs_f64() * 1e3);
            if rt.state.overshoot("files-table") > 1.0 {
                if !saw_pull {
                    saw_pull = true;
                    assert!(
                        row_top(&rt) > rest_top + 1.0,
                        "rep {rep}: the pull draws the rows out of place"
                    );
                }
            } else if saw_pull && rt.state.overshoot("files-table") == 0.0 {
                break;
            }
        }
        assert!(saw_pull, "rep {rep}: the pull past the top overshot");
        assert_eq!(
            rt.state.overshoot("files-table"),
            0.0,
            "rep {rep}: the spring came to rest"
        );
        assert!(
            (row_top(&rt) - rest_top).abs() < 1.0,
            "rep {rep}: the rows spring back to rest"
        );
        let rebuilds = rt.stats.rebuilds - rebuilds_before;
        rebuild_counts.push(rebuilds);
        let frames = times.len();
        let median = median_ms(&mut times);
        println!(
            "perf_bounce_spring rep {rep}: {frames} spring frames, {rebuilds} view rebuilds, \
             {median:.2} ms median per spring frame"
        );
        all_ms.extend(times);
    }
    rebuild_counts.sort_unstable();
    println!(
        "perf_bounce_spring 20000 rows: median {} view rebuilds per bounce \
         (reps {:?}), {:.2} ms median per spring frame",
        rebuild_counts[rebuild_counts.len() / 2],
        rebuild_counts,
        median_ms(&mut all_ms)
    );
}
