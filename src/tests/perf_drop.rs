//! Copying a multi-selection into a folder plans every landing name before it copies
//! anything. The duplicate check scanned a `Vec` of every earlier planned name, so choosing
//! all 20,000 rows and dropping them on a folder compared O(n²) names before the first copy.
//! This times one call to `copy_selection_into` aimed at a destination that does not exist:
//! planning runs over the whole selection, then the first copy fails at once and rolls
//! nothing back.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_drop_copy_plan -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_drop_copy_plan() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    app.listing.select_all();
    assert_eq!(app.listing.len(), 20_000);
    assert_eq!(app.listing.selection_len(), 20_000);
    let destination = dir.path().join("destination-that-does-not-exist");
    black_box(app.copy_selection_into(&destination));
    let mut samples = Vec::with_capacity(5);
    for _ in 0..5 {
        let at = Instant::now();
        black_box(app.copy_selection_into(&destination));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_drop_copy_plan copy_selection_into 20000 selected: {:.3} ms median (samples {:.3?} ms)",
        samples[samples.len() / 2],
        samples
    );
}
