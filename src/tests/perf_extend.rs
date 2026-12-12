//! Shift-extend cost: each Shift+Arrow (or Shift-click) step used to rebuild the whole
//! selected range. This times a successive `click(i, Extend)` sweep from row 0 and reports
//! the median step cost over the last 1,000 steps, where the range is at its largest.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_extend_range -- --ignored --nocapture --test-threads=1
//! ```

use crate::app::listing::SelectMode;
use crate::app::{Entry, Listing};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_extend_range() {
    for range in [10_000usize, 20_000] {
        let mut listing = Listing::default();
        listing.adopt(
            (0..20_000)
                .map(|i| Entry::fixture(&format!("file{i:05}.txt"), false))
                .collect(),
        );
        listing.click(0, SelectMode::Extend);

        let tail = range.saturating_sub(1_000);
        let mut steps = Vec::with_capacity(range - tail);
        let start = Instant::now();
        for index in 1..range {
            let at = Instant::now();
            listing.click(index, SelectMode::Extend);
            if index >= tail {
                steps.push(at.elapsed().as_secs_f64() * 1e3);
            }
            black_box(listing.selection_len());
        }
        let sweep_ms = start.elapsed().as_secs_f64() * 1e3;

        let first = "f:file00000.txt".to_owned();
        let last = format!("f:file{:05}.txt", range - 1);
        assert_eq!(
            listing.selection_len(),
            range,
            "the sweep selects the first {range} rows"
        );
        assert!(listing.is_selected(&first), "the anchor row stays selected");
        assert!(
            listing.is_selected(&last),
            "the sweep's last row is selected"
        );
        assert_eq!(listing.focused(), Some(last.as_str()));

        steps.sort_by(f64::total_cmp);
        let median_step = steps[steps.len() / 2];
        eprintln!(
            "perf_extend_range range={range} rows=20000: sweep {sweep_ms:.3} ms total, \
             median_step_last1000 {median_step:.4} ms, len={} bounds {first}..{last}",
            listing.selection_len()
        );
    }
}
