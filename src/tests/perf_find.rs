//! Find-index rebuild churn bench, ignored by default.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_find_rebuild_churn -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use rune::TextEdit;
use std::hint::black_box;
use std::time::{Duration, Instant};
use tempfile::TempDir;

// Watcher churn while a recursive search shows: writes keep landing in the
// watched tree (in an ignored `target/` folder, alternating with a visible
// notes file), each one reloads the folder and drops the search index, and
// the next search asks for a full fff rebuild. This times fixed 2s windows
// of that loop -- `reload` + `apply_filter` + `settle_find`, which is the
// watcher -> reload -> `finder.invalidate` -> next-find-rebuilds chain --
// with a 10ms pause between cycles, the cadence of the incoming writes.
// The median cycle is one rebuild's wall time (plus whatever delay the
// index build itself waits out before starting), and the cycle count in
// the fixed window is how many full-tree rebuilds the churn drives: a
// build that waits out a quiet period before starting runs far fewer of
// them, at the price of that wait on the one rebuild that does run. The
// tree is nested (100 folders under the root) so the folder scan `reload`
// also asks for stays cheap and the timed cost is the recursive index
// walk. Report only: no threshold asserted, CI noise is not a gate.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_find_rebuild_churn() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("churn.txt"), "x").unwrap();
    for sub in 0..100 {
        let folder = dir.path().join(format!("sub{sub:03}"));
        std::fs::create_dir(&folder).unwrap();
        for i in 0..150 {
            std::fs::write(folder.join(format!("zz-{sub:03}-{i:03}.txt")), "x").unwrap();
        }
        for i in 0..20 {
            std::fs::write(folder.join(format!("notes-{sub:03}-{i:02}.txt")), "x").unwrap();
        }
    }
    let visible = dir.path().join("sub000/notes-000-00.txt");

    let mut app = app(&dir);
    app.search = TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();
    let settled_rows = app.listing.len();
    assert!(
        settled_rows > 0,
        "the bench needs the settled index answering the search"
    );

    // One churn cycle: a write lands, the folder reloads (invalidating the
    // index), the search asks again, and the rebuild is waited out.
    let mut cycle = 0usize;
    let mut churn = |app: &mut crate::app::App| {
        if cycle.is_multiple_of(2) {
            std::fs::write(target.join("churn.txt"), format!("{cycle}")).unwrap();
        } else {
            std::fs::write(&visible, format!("{cycle}")).unwrap();
        }
        cycle += 1;
        let at = Instant::now();
        app.reload();
        app.apply_filter();
        app.settle_find();
        at.elapsed().as_secs_f64() * 1e3
    };
    // Warm-up cycles, outside the timed window.
    for _ in 0..2 {
        black_box(churn(&mut app));
    }

    let window = Duration::from_secs(2);
    let start = Instant::now();
    let mut samples = Vec::new();
    while start.elapsed() < window {
        samples.push(churn(&mut app));
        std::thread::sleep(Duration::from_millis(10));
    }
    let elapsed = start.elapsed().as_secs_f64();
    app.settle_find();
    app.settle_scan();
    assert!(
        !samples.is_empty(),
        "the churn window ran no rebuild cycle at all"
    );
    assert_eq!(
        app.listing.len(),
        settled_rows,
        "after the churn settles, the search sees the same rows as before it"
    );
    let cycles = samples.len();
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let mean = samples.iter().sum::<f64>() / cycles as f64;
    eprintln!(
        "perf_find_rebuild_churn: cycles={cycles} window={elapsed:.2}s \
         builds_per_sec={:.2} median_ms={median:.3} mean_ms={mean:.3} \
         rows={settled_rows} files=17000",
        cycles as f64 / elapsed
    );
}
