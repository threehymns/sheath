//! Frame-time bench for the listing version Rune keys rows by. A refilter or relist that
//! shows the same ids in the same order must leave the version alone, or the frame pays a
//! full rekey (every row's key collected again) to learn nothing moved. Each scenario
//! repeats the no-op change and invalidates before every timed frame, so the frame is a
//! forced commit and the rekey lands inside it; the version stability is also asserted
//! directly, after the timings print.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_listing_version_rekey -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::App;
use rune::{Runtime, TextEdit};
use std::hint::black_box;
use std::time::Instant;

// Times whole frames around `each`, after warm-up frames that run the same action so the
// list is already settled when the sample starts (the `measure` pattern in `perf.rs`).
fn frame_median(
    rt: &mut Runtime<App>,
    frames: usize,
    mut each: impl FnMut(&mut Runtime<App>),
) -> (f64, f64) {
    for _ in 0..10 {
        each(rt);
        rt.frame(1.0 / 60.0);
    }
    let mut samples = Vec::with_capacity(frames);
    for _ in 0..frames {
        each(rt);
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
    )
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_listing_version_rekey() {
    let dir = long_folder(20_000);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    assert_eq!(
        rt.state.listing.len(),
        20_000,
        "the whole folder is realized"
    );

    // A search keystroke whose query leaves the match set standing: the same ranked
    // results land again, so the frame should not rekey them.
    rt.state.search = TextEdit::new("file1");
    rt.state.apply_filter();
    rt.state.settle_find();
    rt.state.apply_filter();
    rt.frame(1.0 / 60.0);
    let matched = rt.state.listing.len();
    assert!(
        matched > 10_000,
        "the query matches most of the folder: {matched}"
    );
    let (median, p95) = frame_median(&mut rt, 60, |rt| {
        rt.state.apply_filter();
        rt.invalidate();
    });
    let version_before = rt.state.listing.version();
    for _ in 0..5 {
        rt.state.apply_filter();
    }
    let version_after = rt.state.listing.version();
    let refilter_stable = version_before == version_after;
    println!(
        "perf_listing_version_rekey same-query refilter 20000: \
         median {median:.3} ms, p95 {p95:.3} ms ({matched} rows)"
    );
    println!(
        "perf_listing_version_rekey same-query version: {version_before} -> {version_after} \
         stable={refilter_stable}"
    );
    black_box(matched);

    // A watcher relist landing identical rows: same folder, same names, same order.
    rt.state.search = TextEdit::new("");
    rt.state.apply_filter();
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.listing.len(), 20_000);
    let relist = |rt: &mut Runtime<App>| {
        rt.state.reload();
        rt.state.settle_scan();
        rt.invalidate();
    };
    let (median, p95) = frame_median(&mut rt, 60, relist);
    let version_before = rt.state.listing.version();
    for _ in 0..3 {
        rt.state.reload();
        rt.state.settle_scan();
    }
    let version_after = rt.state.listing.version();
    let relist_stable = version_before == version_after;
    println!(
        "perf_listing_version_rekey identical relist 20000: \
         median {median:.3} ms, p95 {p95:.3} ms (20000 rows)"
    );
    println!(
        "perf_listing_version_rekey identical relist version: {version_before} -> \
         {version_after} stable={relist_stable}"
    );

    assert!(
        refilter_stable,
        "a refilter showing the same ids must keep the listing version"
    );
    assert!(
        relist_stable,
        "an identical relist must keep the listing version"
    );
}
