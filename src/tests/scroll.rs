use super::helpers::*;
use crate::app::App;
use rune::{Key, KeyEvent, Mods, Runtime, Tx, WheelEvent};

#[test]
fn a_wheel_leaves_the_list_coasting_when_inertia_is_on() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = true;
    rt.frame(0.0);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
    rt.frame(1.0 / 60.0);
    let landed = rt.find("f:file08.txt").expect("the eighth row").1;
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let coasted = rt.find("f:file08.txt").expect("the eighth row").1;
    assert!(
        coasted < landed - 0.5,
        "the rows kept moving after the wheel: {landed} -> {coasted}"
    );
}

#[test]
fn a_fast_trackpad_scroll_never_jumps_back() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    let at = trackpad_burst(&mut rt, 8);
    for pair in at.windows(2) {
        let moved = pair[1] - pair[0];
        assert!(
            (moved - 36.0).abs() < 0.5,
            "a frame moved {moved}, not the wheel's 36: {at:?}"
        );
    }
}

#[test]
fn inertia_carries_the_fingers_speed_without_outrunning_them() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = true;
    rt.frame(0.0);
    let at = trackpad_burst(&mut rt, 8);
    for pair in at.windows(2) {
        let moved = pair[1] - pair[0];
        assert!(
            (moved - 36.0).abs() < 0.5,
            "a frame moved {moved}, not the wheel's 36: {at:?}"
        );
    }

    let lifted = at[at.len() - 1];
    let mut coast = Vec::new();
    for _ in 0..200 {
        rt.frame(1.0 / 60.0);
        coast.push(scroll_offset(&rt));
    }
    let steps: Vec<f32> = coast.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(
        steps[0] > 15.0,
        "the rows keep the finger's speed: {steps:?}"
    );
    for step in &steps {
        assert!(
            *step <= 36.1,
            "the coast never runs ahead of the fingers: {steps:?}"
        );
    }
    for pair in steps.windows(2) {
        assert!(pair[1] <= pair[0] + 0.01, "the coast only slows: {steps:?}");
    }
    let coasted = coast[coast.len() - 1] - lifted;
    assert!(coasted > 100.0, "the rows coast on for {coasted} points");
    assert!(
        steps[steps.len() - 1] < 0.5,
        "the rows come to rest: {steps:?}"
    );
}

#[test]
fn without_inertia_the_list_stops_with_the_wheel() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = false;
    rt.frame(0.0);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
    rt.frame(1.0 / 60.0);
    let landed = rt.find("f:file08.txt").expect("the eighth row").1;
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let stayed = rt.find("f:file08.txt").expect("the eighth row").1;
    assert_eq!(landed, stayed, "with the setting off the list stops");
}

#[test]
fn overscroll_pulls_the_rows_past_the_top_and_springs_them_back() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    let row_top = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("f:file00.txt"))
            .expect("the first row is on screen")
            .rect[1]
    };
    let before = row_top(&rt);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    rt.wheel_event(WheelEvent::new(0.0, 80.0).at(x, y));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.overshoot("files-table") > 1.0,
        "the wheel at the top pulled the rows down: {}",
        rt.state.overshoot("files-table")
    );
    assert!(
        row_top(&rt) > before + 1.0,
        "the rows are drawn out of place, not the viewport"
    );
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.overshoot("files-table"),
        0.0,
        "the rows spring back"
    );
}

#[test]
fn the_command_bar_overscrolls_like_the_list() {
    let dir = long_folder(10);
    let mut rt = runtime(app(&dir));
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    rt.key(command_bar_event(&rt.state, false));
    rt.frame(0.1);
    let (x, y) = rt
        .find("command-scroll")
        .expect("the commands are on screen");
    rt.wheel_event(WheelEvent::new(0.0, 80.0).at(x, y));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.overshoot("command-scroll") > 1.0,
        "the wheel at the top pulls the commands down: {}",
        rt.state.overshoot("command-scroll")
    );
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.overshoot("command-scroll"),
        0.0,
        "the commands spring back"
    );
}

#[test]
fn a_drag_over_the_preview_pushes_the_preview_not_the_list() {
    let dir = long_folder(40);
    std::fs::write(
        dir.path().join("big.txt"),
        "a line of preview text\n".repeat(600),
    )
    .unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:big.txt");
    rt.state.settle_read();
    rt.frame(0.1);
    let [px, py, _, ph] = rt
        .presented("preview-scroll")
        .expect("the preview is on screen")
        .0;
    let list_before = scroll_offset(&rt);
    let preview_before = rt.state.told("preview-scroll").get().offset[1];
    let (x0, y0) = name_point(&rt, "f:big.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(px + 20.0, py + ph - 2.0);
    rt.frame(0.05);
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    let preview_after = rt.state.told("preview-scroll").get().offset[1];
    rt.pointer_up(px + 20.0, py + ph - 2.0);
    rt.frame(0.1);
    assert!(
        preview_after > preview_before + 1.0,
        "the drag at the preview's bottom edge scrolled it: {preview_before} -> {preview_after}"
    );
    assert_eq!(
        scroll_offset(&rt),
        list_before,
        "the list stayed where it was"
    );
}

#[test]
fn a_narrower_window_reveals_the_focused_tile_under_the_new_columns() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    let columns = rt.state.grid_columns();
    rt.state.select_id("f:file59.txt");
    rt.frame(0.1);
    assert_eq!(scroll_offset(&rt), 0.0, "the viewport starts at the top");

    rt.set_viewport((640.0, 760.0), 2.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    assert_ne!(
        rt.state.grid_columns(),
        columns,
        "the narrower window reflows the grid"
    );
    assert_eq!(rt.state.listing.focused(), Some("f:file59.txt"));
    assert!(
        scroll_offset(&rt) > 0.0,
        "the width change scrolled to the focused tile's new row"
    );
    assert!(
        rt.find("f:file59.txt").is_some(),
        "the width change reveals the focused tile at its new row"
    );
}

#[test]
fn without_overscroll_an_end_is_hard() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.state.config.overscroll = false;
    rt.frame(0.0);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    rt.wheel_event(WheelEvent::new(0.0, 80.0).at(x, y));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.overshoot("files-table"), 0.0);
}

/// The reveals a transaction asked for, as (scope, key, centre, animated): the instant
/// centre is centred without gliding, so `animated` stays false.
fn reveals(tx: &Tx) -> Vec<(Option<String>, String, bool, bool)> {
    tx.requested()
        .reveals()
        .map(|r| {
            (
                r.scope.map(str::to_owned),
                r.key.to_owned(),
                r.center,
                r.animated,
            )
        })
        .collect()
}

fn assert_centred(tx: &Tx, key: &str) {
    let asked = reveals(tx);
    assert!(
        asked.iter().any(|(scope, k, centre, animated)| {
            scope.as_deref() == Some("files-table") && k == key && *centre && !*animated
        }),
        "expected an instant centred reveal of {key} in files-table, got {asked:?}"
    );
}

#[test]
fn pending_reveal_centres_the_focused_row_on_the_next_poll() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    // A header sort owes a reveal of the focused row through `pending_reveal`.
    app.sort_by("name");
    let mut tx = Tx::default();
    crate::app::poll(&mut app, 0.0, &mut tx);
    assert_centred(&tx, "f:notes.md");
    assert_eq!(app.listing.focused(), Some("f:notes.md"));
}

#[test]
fn keyboard_and_typeahead_centre_but_click_only_reveals_to_the_edge() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:alpha");

    let mut tx = Tx::default();
    app.move_selection(1, Mods::default(), &mut tx);
    let stepped = app.listing.focused().expect("a row is focused").to_owned();
    assert_centred(&tx, &stepped);

    app.clear_typeahead();
    let mut tx = Tx::default();
    assert!(
        app.typeahead_select("n", &mut tx),
        "typeahead finds notes.md"
    );
    assert_centred(&tx, "f:notes.md");

    // The pointer already sees the row it clicks, so a click keeps the edge reveal.
    let index = (0..app.listing.len())
        .find(|&i| app.listing.row_id(i) == Some("f:file2.txt"))
        .expect("file2.txt is listed");
    let mut tx = Tx::default();
    app.click_row(index, Mods::default(), &mut tx);
    let asked = reveals(&tx);
    assert!(
        asked.iter().any(|(scope, k, centre, animated)| {
            scope.as_deref() == Some("files-table") && k == "f:file2.txt" && !*centre && !*animated
        }),
        "a click edge-reveals file2.txt, got {asked:?}"
    );
}

#[test]
fn keyboard_stepping_in_the_grid_centres_the_virtual_row() {
    let dir = fixture();
    let mut app = app(&dir);
    app.rows_view = [0.0, 0.0, 400.0, 600.0];
    app.select_id("f:alpha");
    app.toggle_layout();
    assert!(app.is_grid(), "the layout switch puts the grid up");

    let mut tx = Tx::default();
    app.move_selection_grid(1, 0, Mods::default(), &mut tx);
    let index = app.selected_index().expect("a tile is focused");
    let key = app.scroll_key(index).expect("the tile has a scroll key");
    assert!(
        key.starts_with("grid-row:"),
        "grid stepping reveals by its virtual row, got {key}"
    );
    assert_centred(&tx, &key);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn leaving_an_archive_by_up_centres_its_row_in_the_folder() {
    use std::io::Write as _;

    let dir = fixture();
    let archive = dir.path().join("bundle.zip");
    {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        writer
            .start_file("readme.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"hello\n").unwrap();
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.open_archive(archive);
    assert!(app.in_archive(), "the archive is open");

    app.up();
    assert!(!app.in_archive(), "Up at the archive's root leaves it");
    app.settle_scan();
    assert_eq!(
        app.listing.focused(),
        Some("f:bundle.zip"),
        "the archive's own row is chosen in the folder around it"
    );

    let mut tx = Tx::default();
    crate::app::poll(&mut app, 0.0, &mut tx);
    assert_centred(&tx, "f:bundle.zip");
}

#[test]
fn typeahead_to_a_far_row_centres_it_in_one_frame() {
    let dir = long_folder(10_000);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    // The first frame lays the list out; later ones record its rect.
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    let viewport_h = rt.state.rows_view[3];
    assert!(viewport_h > 0.0, "the viewport has been laid out");
    let index = (0..rt.state.listing.len())
        .find(|&i| rt.state.listing.row_id(i) == Some("f:file9000.txt"))
        .expect("file9000.txt is listed");

    rt.key(KeyEvent {
        key: Key::Text("file9000".into()),
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.state.listing.focused(), Some("f:file9000.txt"));
    assert_eq!(rt.state.selected_index(), Some(index));
    let expected =
        index as f32 * crate::app::ROW_HEIGHT + crate::app::ROW_HEIGHT * 0.5 - viewport_h * 0.5;
    let offset = scroll_offset(&rt);
    assert!(
        (offset - expected).abs() < 2.0,
        "the far row is centred in one frame: offset {offset}, expected {expected} \
         (index {index}, viewport {viewport_h})"
    );
    assert!(
        rt.find("f:file9000.txt").is_some(),
        "the centred far row is on screen"
    );
}
