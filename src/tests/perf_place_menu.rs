//! Per-build cost of the place and empty-space menus while open: forced view
//! rebuilds with the menu held open, timed against the same rebuilds with it
//! closed, interleaved in rounds on one runner so the shared frame cost cancels
//! and only the menu build (and whatever filesystem work it still does) remains.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_place_menu_frame -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::App;
use crate::places::Places;
use rune::Runtime;
use std::fs;
use std::time::Instant;

/// Whether the menu item keyed `key` reads as disabled in the accessible tree.
fn menu_item_disabled(rt: &Runtime<App>, key: &str) -> bool {
    let tree = rt.accessibility_tree();
    tree.nodes
        .iter()
        .find_map(|(_, node)| (node.author_id() == Some(key)).then_some(node.is_disabled()))
        .unwrap_or_else(|| panic!("no menu item keyed {key:?}"))
}

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    samples[samples.len() / 2]
}

/// Median time of `frames` forced rebuilds, after warm-up rebuilds.
fn measure_frames(rt: &mut Runtime<App>, frames: usize) -> f64 {
    for _ in 0..5 {
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    }
    let mut ms: Vec<f64> = Vec::with_capacity(frames);
    for _ in 0..frames {
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        ms.push(at.elapsed().as_secs_f64() * 1e3);
    }
    median_ms(&mut ms)
}

/// Open-vs-closed median frame time over interleaved rounds: the delta is the
/// menu build's per-frame cost on this runner.
fn menu_delta(
    label: &str,
    rt: &mut Runtime<App>,
    open: &dyn Fn(&mut Runtime<App>),
    close: &dyn Fn(&mut Runtime<App>),
) {
    let mut closed = Vec::new();
    let mut opened = Vec::new();
    let mut deltas = Vec::new();
    for round in 0..9 {
        let (closed_ms, open_ms) = if round % 2 == 0 {
            close(rt);
            let closed_ms = measure_frames(rt, 50);
            open(rt);
            let open_ms = measure_frames(rt, 50);
            (closed_ms, open_ms)
        } else {
            open(rt);
            let open_ms = measure_frames(rt, 50);
            close(rt);
            let closed_ms = measure_frames(rt, 50);
            (closed_ms, open_ms)
        };
        println!(
            "perf_place_menu_frame {label} round {round}: closed {closed_ms:.4} ms \
             open {open_ms:.4} ms delta {:+.4} ms",
            open_ms - closed_ms
        );
        closed.push(closed_ms);
        opened.push(open_ms);
        deltas.push(open_ms - closed_ms);
    }
    println!(
        "perf_place_menu_frame {label}: 9 rounds median_closed {:.4} ms \
         median_open {:.4} ms median_delta {:+.4} ms",
        median_ms(&mut closed),
        median_ms(&mut opened),
        median_ms(&mut deltas)
    );
}

#[test]
#[ignore]
fn perf_place_menu_frame() {
    let dir = fixture();
    // A non-home nested place: the per-frame answers the menu used to ask the
    // filesystem for (is the place a folder, is it home) resolve through its
    // parent chain on every build.
    let nested = dir.path().join("a").join("b").join("c");
    fs::create_dir_all(&nested).unwrap();
    let state = tempfile::tempdir().unwrap();
    let id = format!("folder:{}", nested.display());
    let file = state.path().join("places.kdl");
    write_places(&file, &[(id.clone(), nested.display().to_string())], "");

    let mut app = app(&dir);
    app.places = Places::at(file);
    let mut rt = runtime(app);
    rt.frame(0.0);

    right_click(&mut rt, &format!("place-{id}"));
    assert!(rt.state.place_menu.is_some(), "the place menu opens");
    assert!(rt.find("place-menu-item0").is_some(), "Open is offered");
    assert!(
        !menu_item_disabled(&rt, "place-menu-item4"),
        "Rename on Disk is offered for a non-home nested place"
    );
    rt.state.close_place_menu();
    rt.frame(0.1);
    assert!(rt.state.place_menu.is_none(), "the place menu closes");

    let open_place = |rt: &mut Runtime<App>| {
        rt.state
            .open_place_menu(id.clone(), rune::PointerPress { x: 10.0, y: 10.0 });
    };
    let close_place = |rt: &mut Runtime<App>| rt.state.close_place_menu();
    menu_delta("place-menu", &mut rt, &open_place, &close_place);
    close_place(&mut rt);
    rt.frame(0.1);
    assert!(rt.state.place_menu.is_none(), "the place menu closes again");

    // Open the folder menu through its own handler, at the bottom of the rows
    // view, past the last row: the same point a right click there presses.
    let open_empty = |rt: &mut Runtime<App>| {
        let view = rt.state.rows_view;
        rt.state.row_menu_at(rune::PointerPress {
            x: view[0] + view[2] * 0.5,
            y: view[1] + view[3] - 1.0,
        });
    };
    let close_empty = |rt: &mut Runtime<App>| rt.state.close_empty_menu();
    open_empty(&mut rt);
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_some(), "the folder menu opens");
    close_empty(&mut rt);
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_none(), "the folder menu closes");

    menu_delta("empty-menu", &mut rt, &open_empty, &close_empty);
    close_empty(&mut rt);
    rt.frame(0.1);
    assert!(
        rt.state.empty_menu.is_none(),
        "the folder menu closes again"
    );
}
