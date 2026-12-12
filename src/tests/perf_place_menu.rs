//! Per-frame cost of building the place and empty-space menus while they are open: each
//! frame rebuilds the view with the menu held open, as pointer movement does.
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

/// Median frame time over `frames` forced rebuilds, after warm-up frames.
fn frame_median(label: &str, rt: &mut Runtime<App>, frames: usize) {
    for _ in 0..20 {
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    }
    let mut ms: Vec<f64> = Vec::with_capacity(frames);
    let started = Instant::now();
    for _ in 0..frames {
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        ms.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let total = started.elapsed();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = ms[ms.len() / 2];
    let p95 = ms[((ms.len() as f64 * 0.95) as usize).min(ms.len() - 1)];
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    println!(
        "perf_place_menu_frame {label}: {frames} frames median {median:.4} ms \
         p95 {p95:.4} ms mean {mean:.4} ms total {total:.3?} \
         ({:.1} ns/frame)",
        total.as_nanos() as f64 / frames as f64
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
    frame_median("place-menu", &mut rt, 1000);
    assert!(
        rt.state.place_menu.is_some(),
        "the place menu stays open across frames"
    );

    rt.state.close_place_menu();
    rt.frame(0.1);
    assert!(rt.state.place_menu.is_none(), "the place menu closes");

    // Open the folder menu through its own handler, at the bottom of the rows
    // view, past the last row: the same point a right click there presses.
    let view = rt.state.rows_view;
    rt.state.row_menu_at(rune::PointerPress {
        x: view[0] + view[2] * 0.5,
        y: view[1] + view[3] - 1.0,
    });
    rt.frame(0.1);
    assert!(rt.state.empty_menu.is_some(), "the folder menu opens");
    assert!(
        rt.find("empty-menu-item0").is_some(),
        "New Folder is offered"
    );
    frame_median("empty-menu", &mut rt, 1000);
    assert!(
        rt.state.empty_menu.is_some(),
        "the folder menu stays open across frames"
    );
}
