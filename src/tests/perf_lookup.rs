//! Resolving many rows by id: `Listing::find` scanned the whole listing for every id, so the
//! loops that resolve a multi-selection (`entry_snapshot`/`entry_name` in the sheet actions
//! and in the sheet's per-frame name list) were quadratic in the selected row count. With all
//! 20,000 rows chosen, opening the Move sheet resolves each id through `entry_snapshot`, and
//! each rendered Trash-sheet frame resolves every chosen name. This times the raw lookups,
//! opening the Move sheet, and invalidated frames with the confirm sheet open.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_lookup -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::SheetKind;
use std::hint::black_box;
use std::time::Instant;

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_lookup() {
    let dir = long_folder(20_000);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.listing.select_all();
    assert_eq!(rt.state.listing.selection_len(), 20_000);
    let ids: Vec<String> = (0..rt.state.listing.len())
        .filter_map(|i| rt.state.listing.row_id(i).map(str::to_owned))
        .collect();
    assert_eq!(ids.len(), 20_000, "the folder has every row on screen");

    // Warm up the lookup path so a one-time table build is not mistaken for the steady state.
    for _ in 0..2 {
        for id in &ids {
            black_box(rt.state.listing.find(id).is_some());
        }
        rt.state.begin_move();
        assert!(
            matches!(
                rt.state.sheet.as_ref().map(|sheet| sheet.kind),
                Some(SheetKind::Move)
            ),
            "the Move sheet opened for the whole selection"
        );
        rt.state.close_sheet();
    }

    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        for id in &ids {
            black_box(rt.state.listing.find(id).is_some());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "perf_lookup find x20000: {:.3} ms (median of 9)",
        median(&mut samples)
    );

    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        rt.state.begin_move();
        let elapsed = at.elapsed().as_secs_f64() * 1e3;
        assert!(
            matches!(
                rt.state.sheet.as_ref().map(|sheet| sheet.kind),
                Some(SheetKind::Move)
            ),
            "the Move sheet opened for the whole selection"
        );
        rt.state.close_sheet();
        samples.push(elapsed);
    }
    println!(
        "perf_lookup open Move sheet 20000 selected: {:.3} ms (median of 9)",
        median(&mut samples)
    );

    // The confirm sheet's name list resolves every chosen row on each view build.
    rt.state.begin_trash();
    assert!(
        matches!(
            rt.state.sheet.as_ref().map(|sheet| sheet.kind),
            Some(SheetKind::Trash)
        ),
        "the Trash sheet opened for the whole selection"
    );
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(
        rt.find("trash-submit").is_some(),
        "the confirm sheet is on screen"
    );
    let mut samples = Vec::with_capacity(5);
    for _ in 0..5 {
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "perf_lookup Trash-sheet frame 20000 selected: {:.3} ms (median of 5)",
        median(&mut samples)
    );
}

// Opening the Move sheet with search hits from many different folders: `begin_move`
// collected every distinct parent folder in a Vec, checking membership with a linear
// `contains` for every selected row. With N distinct parents that scans N paths N times.
// The full `begin_move` is timed on real rows returned by the recursive finder.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_begin_move_many_parents() {
    for (count, samples) in [(1_000usize, 7usize), (4_000, 5)] {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..count {
            let parent = dir.path().join(format!("parent-{i:05}"));
            std::fs::create_dir(&parent).unwrap();
            std::fs::write(parent.join(format!("hit-{i:05}.txt")), "x").unwrap();
        }
        let mut app = app(&dir);
        app.search.text = "hit-".into();
        app.apply_filter();
        app.settle_find();
        let hits: std::collections::BTreeSet<String> = (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .filter(|entry| !entry.is_dir && entry.name.starts_with("hit-"))
            .map(|entry| entry.id.clone())
            .collect();
        assert_eq!(hits.len(), count, "every hit is listed");
        app.listing.set_selection(hits);
        app.sync_focus();
        assert_eq!(app.selection_len(), count);
        for _ in 0..2 {
            app.begin_move();
            app.close_sheet();
        }
        let mut timings = Vec::with_capacity(samples);
        for _ in 0..samples {
            let at = Instant::now();
            app.begin_move();
            let elapsed = at.elapsed().as_secs_f64() * 1e3;
            let sheet = app.sheet.as_ref().expect("the Move sheet opens");
            assert_eq!(sheet.kind, SheetKind::Move);
            assert_eq!(sheet.edit.text, dir.path().display().to_string());
            app.close_sheet();
            timings.push(elapsed);
        }
        println!(
            "perf_begin_move_many_parents distinct parents={count}: {:.3} ms (median of {samples})",
            median(&mut timings)
        );
    }
}
