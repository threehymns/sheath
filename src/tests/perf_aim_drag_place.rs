//! A drag wiggling inside one sidebar place row: every pointer move re-aims, and the
//! mid-row aim asks whether the place is the folder on screen, names the place, and
//! resolves move-or-copy against the volumes. Times 1,000 `drag_to` wiggles inside the
//! seeded row over a 10,000-row listing, reports only.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_aim_drag_place -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::places::Section;
use rune::Mods;
use std::hint::black_box;
use std::time::Instant;

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// A press on the first row's name starts the drag; the place row is seeded at the
// rect the sidebar-place drag test uses, over a sibling folder spelled differently
// from the folder on screen, so a lexical miss pays the canonicalizes on the old
// code. The wiggle stays in the row's middle, where the aim resolves a folder, and
// carries no modifier, so the volume question is asked on every unmemoized move.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_aim_drag_place() {
    let dir = long_folder(10_000);
    std::fs::create_dir(dir.path().join("moved")).unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let rect = [20.0, 620.0, 180.0, 40.0];
    let destination = dir.path().join("moved");
    rt.state.set_place_at(
        "test-place".to_owned(),
        rect,
        destination,
        Section::Favourites,
        0,
    );
    let (x0, y0) = name_point(&rt, "f:file00.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    let wiggle = |state: &mut crate::app::App, i: usize| {
        state.drag_to(
            (rect[0] + 40.0 + (i % 3) as f32, rect[1] + 20.0),
            Mods::default(),
        );
    };
    for i in 0..10 {
        wiggle(&mut rt.state, i);
    }
    assert_eq!(
        rt.state.drop_place(),
        Some("test-place"),
        "the wiggle aims at the seeded place row"
    );
    black_box(rt.state.drop_place());
    let mut samples = Vec::with_capacity(15);
    for _ in 0..15 {
        let at = Instant::now();
        for i in 0..1_000 {
            wiggle(&mut rt.state, i);
            black_box(rt.state.drop_place());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    assert_eq!(
        rt.state.drop_place(),
        Some("test-place"),
        "the aim still lands on the place after the timed wiggles"
    );
    let median = median(&mut samples);
    println!(
        "aim_drag place wiggle, 10000 rows: {median:.3} ms per 1000 drag_to (median of 15)"
    );
    println!("perf_aim_drag_place MEDIAN_MS {median:.3}");
}
