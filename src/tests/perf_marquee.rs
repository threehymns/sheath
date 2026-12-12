//! Grid marquee over a full selection: with every row chosen, each pointer move (and each
//! poll while dragging) used to union or symmetric-difference the press-time base -- 20,000
//! cloned ids into a fresh set -- even for a 2px move inside one tile whose swept rows did
//! not change. This times the Move handler (`drag_to`) for alternating 2px-apart points
//! inside one tile, where the swept indices stay fixed, after a Cmd press between tiles
//! (a toggle box on the select-all base) has swept a fixed box over the diagonal tile.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_grid_marquee_extend -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::{TILE_GAP, TILE_WIDTH};
use rune::{Mods, PhysicalInput};
use std::time::Instant;

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_grid_marquee_extend() {
    let _dir = long_folder(20_000);
    let mut rt = runtime(app(&_dir));
    rt.state.toggle_layout();
    rt.frame(0.0);
    assert!(rt.state.is_grid(), "the runtime starts in the grid");
    rt.state.listing.select_all();
    rt.frame(0.1);
    assert_eq!(rt.state.listing.selection_len(), 20_000);

    let columns = rt.state.grid_columns();
    assert!(columns > 1, "the window fits several tiles across");
    let first = rt
        .state
        .listing
        .row_id(0)
        .expect("the first tile")
        .to_owned();
    let diag = rt
        .state
        .listing
        .row_id(columns + 1)
        .expect("the diagonal tile")
        .to_owned();
    let (x0, y0) = rt.find(&first).expect("the first tile is on screen");
    let (cx, cy) = rt.find(&diag).expect("the diagonal tile is on screen");
    let toggle = command();
    rt.physical_input(PhysicalInput::Modifiers(toggle));
    // A press in the gap right of the first tile starts a box; a press on a tile in the
    // grid picks the tile up as a file drag instead.
    rt.pointer_down(x0 + TILE_WIDTH / 2.0 + TILE_GAP / 2.0, y0);
    rt.frame(0.05);
    assert!(
        rt.state.marquee.is_some(),
        "a press between tiles starts a box instead of a file drag"
    );
    rt.pointer_move(cx, cy);
    rt.frame(0.05);
    assert!(
        rt.state.marquee.as_ref().is_some_and(|m| m.dragging),
        "the box is dragging after the move"
    );
    let expected = rt.state.selected_ids();
    assert!(
        !expected.is_empty() && expected.len() < 20_000,
        "the toggle box deselected the tiles it swept: {} of 20000 remain",
        expected.len()
    );
    let swept = 20_000 - expected.len();

    // Two points 2px apart inside the diagonal tile: the box edge moves, the swept
    // tiles do not. Warm-up first so the steady state is what is timed.
    let points = [(cx - 1.0, cy), (cx + 1.0, cy)];
    for tick in 0..10 {
        rt.state.drag_to(points[tick % 2], toggle);
    }
    let mut samples = Vec::with_capacity(60);
    for tick in 0..60 {
        let at = Instant::now();
        rt.state.drag_to(points[tick % 2], toggle);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }

    rt.pointer_up(points[1].0, points[1].1);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
    assert_eq!(
        rt.state.selected_ids(),
        expected,
        "repeated moves inside one tile leave the swept selection identical"
    );

    samples.sort_by(f64::total_cmp);
    eprintln!(
        "perf_grid_marquee_extend toggle grid 20000 selected swept={swept}: \
         median {:.3} ms, p95 {:.3} ms per move (drag_to)",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize]
    );
}
