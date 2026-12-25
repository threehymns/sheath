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

// Submitting the Move sheet plans the whole selection before moving anything. With all 20,000
// rows selected, the planner checked every planned name against a `Vec` of earlier names,
// canonicalized both the destination and every source parent, and statted every source. This
// times submit against a destination holding a collision at the last selected name, so the
// whole selection is planned and then refused before any rename.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_move_submit_plan() {
    let base = tempfile::tempdir().unwrap();
    let source = base.path().join("source");
    let destination = base.path().join("destination");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&destination).unwrap();
    for i in 0..20_000usize {
        std::fs::write(source.join(format!("file{i:02}.txt")), "x").unwrap();
    }
    let mut app = crate::app::App::open_with(source, crate::settings::Settings::default());
    app.store = crate::config::Store::none();
    app.keybinds = crate::keybinds::Keybinds::defaults();
    app.recorders = crate::keybinds::Keybinds::recorders();
    app.inspector.set_open(app.config.inspector);
    app.views = crate::views::Views::default();
    app.rules = crate::rules::Rules::default();
    app.rule_error = None;
    app.reload();
    app.settle_scan();
    assert_eq!(app.listing.len(), 20_000);
    app.listing.select_all();
    let last_name = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .last()
        .expect("the folder has rows")
        .name
        .clone();
    std::fs::write(destination.join(last_name), "x").unwrap();

    let mut samples = Vec::with_capacity(3);
    for _ in 0..3 {
        app.begin_move();
        let sheet = app.sheet.as_mut().expect("the move sheet opens");
        sheet.edit.replace_text(destination.display().to_string());
        let at = Instant::now();
        app.submit_sheet(&mut rune::Tx::default());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        let error = app
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.error.as_deref())
            .expect("the collision is refused");
        assert!(
            error.contains("already exists"),
            "unexpected error: {error}"
        );
        app.close_sheet();
    }
    println!(
        "perf_move_submit_plan 20000 selected: {:.3} ms median (samples {:.3?} ms)",
        median(&mut samples),
        samples
    );
}
