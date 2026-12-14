use super::helpers::*;
use crate::app::pick::{Mode, Pick, Request};
use rune::{Mods, PhysicalInput};

/// A picker request with only the parts the footer's field reads.
fn pick_request(mode: Mode, multiple: bool) -> Request {
    Request {
        mode,
        multiple,
        modal: true,
        print0: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
        choices: Vec::new(),
    }
}

#[test]
fn dragging_a_box_selects_the_rows_it_covers() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    drag_box(&mut rt, "f:file2.txt", Mods::default());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "a plain box replaces the selection with the rows it swept"
    );
    assert!(rt.state.marquee.is_none(), "the box ends with the button");
}

#[test]
fn a_shift_drag_adds_the_box_to_the_selection() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    drag_box(&mut rt, "f:file2.txt", shift());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:alpha", "f:file2.txt", "f:file10.txt", "f:notes.md"],
        "Shift keeps what was selected and adds the box"
    );
}

#[test]
fn a_ctrl_drag_toggles_the_rows_in_the_box() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    drag_box(&mut rt, "f:file2.txt", command());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file10.txt", "f:notes.md"],
        "Cmd/Ctrl toggles the rows the box covers"
    );
}

#[test]
fn a_ctrl_shift_drag_keeps_the_selection_and_adds_the_box() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    drag_box(&mut rt, "f:file2.txt", control_shift());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:alpha", "f:file2.txt", "f:file10.txt", "f:notes.md"],
        "Ctrl+Shift+drag adds the box and keeps the rest"
    );
}

#[test]
fn select_all_mid_box_is_overwritten_by_the_next_sweep_in_the_same_cell() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    // A plain box over the last three rows, held down.
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find("f:file2.txt").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "the box swept its rows"
    );

    // Ctrl/Cmd+A without releasing the pointer: `select_all` is what that
    // chord performs, and it changes the selection behind the held box.
    rt.state.select_all();
    assert_eq!(
        rt.state.selection_len(),
        4,
        "the external select-all took effect"
    );

    // A move that stays over the rows already swept re-derives the box
    // selection, as it did before the sweep cache: the cache must not
    // mistake the select-all for the sweep's own result.
    rt.pointer_move(x + 2.0, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "the next sweep restores the box selection even inside the same cell"
    );

    rt.pointer_up(x + 2.0, y1);
    rt.frame(0.1);
}

#[test]
fn typed_pick_name_is_restored_to_the_swept_rows_by_a_same_cell_sweep() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&pick_request(Mode::Open, true)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    // A plain box over the last three rows, held down.
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find("f:file2.txt").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "the box swept its rows"
    );

    // An existing filename typed in the field without releasing the pointer: the field
    // is the user's now, and Accept would answer the typed path, not the swept rows.
    rt.state.pick_name().text = "notes.md".to_owned();
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("notes.md")],
        "the typed name is the answer before the next sweep"
    );

    // A move that stays over the rows already swept must still hand the field back to
    // them: the sweep cache must not skip `pick_adopt_selection` for a typed field.
    rt.pointer_move(x + 2.0, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "the box selection stands"
    );
    assert_eq!(
        rt.state.pick_name().text,
        "file2.txt, file10.txt, notes.md",
        "the field names the swept rows again, not the typed path"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [
            dir.path().join("file2.txt"),
            dir.path().join("file10.txt"),
            dir.path().join("notes.md")
        ],
        "Accept answers the swept rows, not the typed file"
    );

    rt.pointer_up(x + 2.0, y1);
    rt.frame(0.1);
}

#[test]
fn typed_save_name_is_cleared_by_a_same_cell_sweep_with_no_mirror_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&pick_request(Mode::Save, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    // A plain box over the last three rows, held down. Several swept rows have no
    // single name a `save` field could mirror, so this is the empty-mirror case.
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find("f:file2.txt").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.selection_len(), 3, "the box swept its rows");

    rt.state.pick_name().text = "report".to_owned();
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("report")],
        "the typed save name is the answer before the next sweep"
    );

    rt.pointer_move(x + 2.0, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.selection_len(), 3, "the box selection stands");
    assert!(
        rt.state.pick_name().text.is_empty(),
        "the sweep hands the field back even with no mirror name to show"
    );
    assert!(
        rt.state.pick_answer().is_empty(),
        "Accept answers from the swept rows alone, which name no file to save over"
    );

    rt.pointer_up(x + 2.0, y1);
    rt.frame(0.1);
}

#[test]
fn typed_folder_name_is_cleared_by_a_same_cell_sweep_with_no_mirror_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&pick_request(Mode::Folder, false)));
    let mut rt = runtime(app);
    rt.frame(0.0);

    // A plain box over the last three rows (files), held down: no folder name for
    // a `folder` field to mirror, so this is the empty-mirror case.
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find("f:file2.txt").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.selection_len(), 3, "the box swept its rows");

    rt.state.pick_name().text = "alpha".to_owned();
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path().join("alpha")],
        "the typed folder is the answer before the next sweep"
    );

    rt.pointer_move(x + 2.0, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.selection_len(), 3, "the box selection stands");
    assert!(
        rt.state.pick_name().text.is_empty(),
        "the sweep hands the field back even with no mirror name to show"
    );
    assert_eq!(
        rt.state.pick_answer(),
        [dir.path()],
        "Accept answers from the swept rows alone: no folder chosen, the folder on screen"
    );

    rt.pointer_up(x + 2.0, y1);
    rt.frame(0.1);
}

#[test]
fn a_press_without_moving_is_still_a_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x, y) = rt.find("f:file2.txt").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    assert!(
        rt.find("marquee").is_none(),
        "no box is drawn before the pointer moves"
    );
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(rt.state.selected_ids(), ["f:file2.txt"]);
    assert!(rt.state.marquee.is_none());
}

#[test]
fn a_box_held_at_the_edge_stays_on_the_rows_it_started_on() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let [x, top, _, height] = rt.presented("files-table").expect("the list").0;
    let (x, from) = (x + 40.0, top + 120.0);
    let to = top + height - 4.0;
    let at_press = scroll_offset(&rt);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt.pointer_down(x, from);
    rt.frame(0.05);
    rt.pointer_move(x, to);
    rt.frame(0.05);

    let before = scroll_offset(&rt);
    for _ in 0..2 {
        rt.frame(1.0 / 60.0);
    }
    let scrolled = scroll_offset(&rt) - at_press;
    assert!(
        scroll_offset(&rt) > before + 10.0,
        "the edge scrolled the rows: {before} -> {}",
        scroll_offset(&rt)
    );
    let [_, box_top, _, _] = rt.state.marquee_rect().expect("the box is drawn");
    let row_top = rt.presented("f:file04.txt").expect("the row").0[1];
    assert!(
        (box_top - row_top).abs() < 2.0,
        "the box's corner stays on the row it started on: {box_top} vs {row_top} at {scrolled} points scrolled"
    );
    assert!(
        rt.state.is_selected("f:file04.txt"),
        "the row the box started on is still swept"
    );

    rt.pointer_up(x, to);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
}

#[test]
fn a_box_that_scrolls_a_screen_keeps_the_rows_that_left_it() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let [x, top, _, height] = rt.presented("files-table").expect("the list").0;
    let (x, from) = (x + 40.0, top + 120.0);
    let to = top + height - 4.0;
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt.pointer_down(x, from);
    rt.frame(0.05);
    rt.pointer_move(x, to);
    rt.frame(0.05);

    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        scroll_offset(&rt) > height,
        "the rows scrolled past a screen: {}",
        scroll_offset(&rt)
    );
    assert!(
        rt.state.is_selected("f:file04.txt"),
        "the box still holds the row it started on, off screen"
    );
    assert!(
        !rt.state.is_selected("f:file03.txt"),
        "the row above where the box started is not swept"
    );
    assert!(
        rt.state.selection_len() > 30,
        "the box swept more than one screen of rows: {}",
        rt.state.selection_len()
    );
    let [_, _, _, box_height] = rt.state.marquee_rect().expect("the box is drawn");
    assert!(
        box_height > height,
        "the box is as tall as the rows it spans, not the viewport it is clipped to: \
         {box_height} vs {height}"
    );

    rt.pointer_up(x, to);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
}

#[test]
fn a_drag_draws_the_box_while_the_button_is_down() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x0, y0) = rt.find("files-table").expect("the list is on screen");
    let (_, y1) = rt.find("f:notes.md").expect("the row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x0 + 20.0, y1);
    rt.frame(0.05);
    assert!(
        rt.find("marquee").is_some(),
        "the box is drawn while dragging"
    );
    rt.pointer_up(x0 + 20.0, y1);
    rt.frame(0.1);
    assert!(rt.find("marquee").is_none(), "and goes with the button");
}
