//! Opening the trash sheet with every row selected, and painting it: the sheet lists
//! the first few selected names, and resolving those names used to scan the whole
//! listing once per selected row on every view build while the sheet was open.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_trash_sheet_names -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_trash_sheet_names() {
    let dir = long_folder(20_000);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.config.confirm_trash = true;
    rt.state.listing.select_all();
    assert_eq!(rt.state.listing.len(), 20_000);
    assert_eq!(rt.state.listing.selection_len(), 20_000);
    // Warm-up opens and paints the sheet twice, outside the clock.
    for _ in 0..2 {
        rt.state.close_sheet();
        rt.state.begin_trash();
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.sheet.as_ref().map(|sheet| sheet.targets.len()),
        Some(20_000),
        "the bench needs the trash sheet open on every selected row"
    );
    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        rt.state.close_sheet();
        let at = Instant::now();
        rt.state.begin_trash();
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    black_box(&samples);
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    println!(
        "perf_trash_sheet_names trash_sheet_open_and_frame 20000 selected: \
         {median:.3} ms (median of 9)"
    );
    println!("perf_trash_sheet_names MEDIAN_MS {median:.3}");
}
