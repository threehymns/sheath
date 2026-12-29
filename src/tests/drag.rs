use super::helpers::*;
use rune::{Mods, PhysicalInput, WheelEvent};
use std::fs;
use std::path::PathBuf;

fn drive(name: &str, mountpoint: Option<PathBuf>) -> crate::drives::Drive {
    crate::drives::Drive {
        id: format!("volume:{name}"),
        name: name.to_owned(),
        device: format!("/dev/{name}"),
        mountpoint,
        kind: crate::drives::DriveKind::Storage,
    }
}

fn place_rect(rt: &rune::Runtime<crate::app::App>, prefix: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
        .map(|e| e.rect)
        .expect("the place is in the sidebar")
}

fn empty_space(rt: &rune::Runtime<crate::app::App>) -> (f32, f32) {
    let (view, _) = rt.presented("files-table").expect("the list is on screen");
    (view[0] + 20.0, view[1] + view[3] - 24.0)
}

#[test]
fn dragging_a_row_onto_a_folder_moves_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    drag_row(&mut rt, "f:file2.txt", "f:alpha");

    assert!(
        dir.path().join("alpha").join("file2.txt").exists(),
        "the file landed in the folder it was dropped on"
    );
    assert!(!dir.path().join("file2.txt").exists());
    assert!(rt.state.error.is_none());
}

#[test]
fn dragging_a_selection_onto_a_folder_moves_all_of_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    drag_row(&mut rt, "f:file10.txt", "f:alpha");

    for name in ["file2.txt", "file10.txt", "notes.md"] {
        assert!(
            dir.path().join("alpha").join(name).exists(),
            "{name} moved with the selection"
        );
        assert!(!dir.path().join(name).exists());
    }
}

#[test]
fn dropping_a_row_on_a_file_or_empty_space_moves_nothing() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    drag_row(&mut rt, "f:file2.txt", "f:notes.md");
    assert!(dir.path().join("file2.txt").exists());

    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("files-table").expect("the list is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(dir.path().join("file2.txt").exists());
    assert!(rt.state.file_drag.is_none());
}

#[test]
fn a_drag_from_an_unselected_rows_columns_sweeps_a_box() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);

    let (x, y) = rt.find("f:file2.txt").expect("the row is on screen");
    let view = rt.state.rows_view;
    let size_x = view[0] + view[2] - rt.state.date_width - rt.state.size_width / 2.0;
    let date_x = view[0] + view[2] - rt.state.date_width / 2.0;
    for (column, at) in [("size", size_x), ("date", date_x)] {
        assert!(
            at > x,
            "the {column} column is right of the name cell: {at} against {x}, view {view:?}"
        );

        rt.pointer_down(at, y);
        rt.pointer_up(at, y);
        rt.frame(0.1);
        assert_eq!(
            rt.state.listing.focused(),
            Some("f:file2.txt"),
            "a click in the {column} column selects the row"
        );

        rt.state.select_id("f:notes.md");
        rt.frame(0.05);
        rt.pointer_down(at, y);
        rt.frame(0.05);
        rt.pointer_move(at, y + crate::app::ROW_HEIGHT);
        rt.frame(0.05);
        assert!(
            rt.state.marquee.is_some(),
            "a drag in the {column} column draws a box"
        );
        assert!(
            rt.state.file_drag.is_none(),
            "no row is picked up in the {column} column"
        );
        assert!(rt.find("drag-badge").is_none(), "nothing is dragged");
        rt.pointer_up(at, y + crate::app::ROW_HEIGHT);
        rt.frame(0.1);
        assert_eq!(
            rt.state.selection_len(),
            2,
            "the box swept the pressed row and the one below it"
        );
        assert!(
            dir.path().join("file2.txt").exists(),
            "the file stayed where it was"
        );
    }
}

#[test]
fn a_drag_on_a_selected_row_picks_it_up_from_anywhere() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);

    let (row, _) = rt.presented("f:file2.txt").expect("the row is on screen");
    let y = row[1] + row[3] * 0.5;
    let view = rt.state.rows_view;
    let size_x = view[0] + view[2] - rt.state.date_width - rt.state.size_width / 2.0;
    let (name, _) = rt.presented("name-f:file2.txt").expect("the name is drawn");
    let blank = name[0] + name[2] + 20.0;
    let cell_right = view[0] + view[2] - rt.state.size_width - rt.state.date_width;
    assert!(
        blank < cell_right,
        "the press lands past the name, inside the name column: {blank} against {cell_right}"
    );

    for at in [blank, size_x] {
        rt.state.select_id("f:file2.txt");
        rt.frame(0.1);
        rt.pointer_down(at, y);
        rt.frame(0.05);
        rt.pointer_move(at + 40.0, y + 12.0);
        rt.frame(0.05);
        assert!(
            rt.state
                .file_drag
                .as_ref()
                .is_some_and(|drag| drag.dragging),
            "a selected row is picked up from {at}"
        );
        assert!(
            rt.state.marquee.is_none(),
            "no box starts on a selected row"
        );
        assert!(
            rt.find("drag-badge").is_some(),
            "the drag says what it carries"
        );

        rt.pointer_move(at, y);
        rt.frame(0.05);
        rt.pointer_up(at, y);
        rt.frame(0.1);
        assert!(dir.path().join("file2.txt").is_file(), "nothing moved");
    }
}

#[test]
fn dragging_a_row_against_an_edge_scrolls_the_rows_under_it() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..40 {
        fs::create_dir(dir.path().join(format!("d{i:02}"))).unwrap();
    }
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let (x, y) = name_point(&rt, "f:d00");
    let [_, top, _, height] = rt.presented("files-table").expect("the list").0;
    let edge = top + height - 4.0;

    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, edge);
    rt.frame(0.05);
    let aimed = rt
        .state
        .drop_row()
        .expect("a folder row is under the pointer");
    let before = scroll_offset(&rt);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    let after = scroll_offset(&rt);
    let passed = rt
        .state
        .drop_row()
        .expect("a folder row is under the pointer");
    assert!(
        after > before + 10.0,
        "the rows scrolled under the drag: {before} -> {after}"
    );
    assert!(
        passed > aimed,
        "the drop follows the rows that passed under the pointer: {aimed} -> {passed}"
    );

    let [_, header_top, _, header_height] = rt.presented("header").expect("the header").0;
    rt.pointer_move(x, header_top + header_height * 0.5);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        scroll_offset(&rt) < after - 10.0,
        "the edge scrolled back up over the header: {after} -> {}",
        scroll_offset(&rt)
    );

    rt.pointer_move(x, top + 4.0);

    rt.pointer_move(x, top + 200.0);
    rt.frame(1.0 / 60.0);
    let [x1, y1, _, h] = rt.presented("f:d05").expect("a folder row is on screen").0;
    let (x1, y1) = (x1 + 40.0, y1 + h * 0.5);
    rt.pointer_move(x1, y1);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(
        dir.path().join("d05").join("d00").is_dir(),
        "the row was dropped on the folder it ended over"
    );
}

#[test]
fn a_press_near_the_edge_does_not_scroll_before_the_drag_starts() {
    let dir = long_folder(40);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let (vx, vy) = rt.find("files-table").expect("the list is on screen");
    for _ in 0..2 {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(vx, vy));
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let [_, top, _, height] = rt.presented("files-table").expect("the list").0;
    let bottom = top + height;
    let (x, y) = (0..40)
        .filter_map(|i| {
            let [x, y, _, h] = rt.presented(&format!("name-f:file{i:02}.txt"))?.0;
            let center = y + h * 0.5;
            (center > top && center < bottom).then_some((x + 4.0, center))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("a row is on screen");
    assert!(
        y > bottom - 48.0,
        "the row is in the bottom edge zone: {y} against {bottom}"
    );
    let before = scroll_offset(&rt);

    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x, y + 1.0);
    rt.frame(0.05);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| !drag.dragging),
        "a one-point move is still a press, not a drag"
    );
    assert!(
        (scroll_offset(&rt) - before).abs() < 0.01,
        "the edge did not scroll during the press: {before} -> {}",
        scroll_offset(&rt)
    );
    rt.pointer_up(x, y + 1.0);
    rt.frame(0.1);
}

#[test]
fn dragging_a_column_edge_does_not_scroll_the_rows() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    for _ in 0..3 {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let before = scroll_offset(&rt);
    assert!(before > 100.0, "the list is scrolled down: {before}");

    let (gx, gy) = rt.find("size/resize").expect("the resize handle");
    rt.pointer_down(gx, gy);
    rt.frame(0.05);
    rt.pointer_move(gx + 30.0, gy);
    rt.frame(0.05);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        (scroll_offset(&rt) - before).abs() < 0.01,
        "resizing a column did not scroll the list: {before} -> {}",
        scroll_offset(&rt)
    );
    rt.pointer_up(gx + 30.0, gy);
    rt.frame(0.1);
}

#[test]
fn dragging_the_terminal_grip_does_not_scroll_the_rows() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.term.open(dir.path().to_path_buf());
    rt.frame(0.1);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    for _ in 0..3 {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let before = scroll_offset(&rt);
    assert!(before > 100.0, "the list is scrolled down: {before}");

    let (gx, gy) = rt.find("terminal-grip").expect("the terminal grip");
    rt.pointer_down(gx, gy);
    rt.frame(0.05);
    rt.pointer_move(gx, gy - 12.0);
    rt.frame(0.05);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        (scroll_offset(&rt) - before).abs() < 0.01,
        "resizing the terminal did not scroll the list: {before} -> {}",
        scroll_offset(&rt)
    );
    rt.pointer_up(gx, gy - 12.0);
    rt.frame(0.1);
}

#[test]
fn an_option_drag_draws_a_box_over_the_rows_and_scrolls_at_the_edge() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let [x, top, _, height] = rt.presented("files-table").expect("the list").0;
    let x = x + 40.0;

    rt.physical_input(PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt.pointer_down(x, top + 10.0);
    rt.frame(0.05);
    rt.pointer_move(x, top + 100.0);
    rt.frame(0.05);
    assert!(
        rt.state.marquee.is_some(),
        "Option starts a box over the rows"
    );
    assert!(rt.state.file_drag.is_none(), "no row is being dragged");
    let swept = rt.state.selection_len();
    assert!(swept > 1, "the box swept the rows it covers: {swept}");

    rt.pointer_move(x, top + height - 4.0);
    rt.frame(0.05);
    let before = scroll_offset(&rt);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        scroll_offset(&rt) > before + 10.0,
        "the box's edge scrolled the rows: {before} -> {}",
        scroll_offset(&rt)
    );
    assert!(
        rt.state.selection_len() > swept,
        "the box took the rows that scrolled under it: {swept} -> {}",
        rt.state.selection_len()
    );

    rt.pointer_up(x, top + height - 4.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
    assert!(rt.state.marquee.is_none(), "the box ends with the button");
    assert!(
        rt.state.selection_len() > swept,
        "the release keeps what the box swept"
    );
}

#[test]
fn a_row_drag_shows_a_badge_and_no_selection_box() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("f:alpha").expect("the folder row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);

    assert!(
        rt.find("drag-badge").is_some(),
        "the drag says what it carries"
    );
    assert!(rt.find("marquee").is_none(), "a row drag draws no box");
    assert_eq!(rt.state.drop_row(), Some(0), "the folder row highlights");

    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(rt.find("drag-badge").is_none());
}

#[test]
fn a_stale_drop_row_follows_a_readopted_and_resorted_listing() {
    fn index_of(app: &crate::app::App, path: &std::path::Path) -> Option<usize> {
        (0..app.listing.len()).find(|&i| app.listing.row(i).is_some_and(|entry| entry.path == path))
    }

    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("f:alpha").expect("the folder row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);

    let alpha = dir.path().join("alpha");
    let alpha_first = index_of(&rt.state, &alpha).expect("alpha is listed");
    // Stage the stale aim a reload leaves behind: the cached index now names another
    // row, while row_path still names alpha, so drop_row must rescan (and cache).
    let stale = (alpha_first + 1) % rt.state.listing.len();
    {
        let drag = rt
            .state
            .file_drag
            .as_mut()
            .expect("the press starts a drag");
        assert_eq!(drag.row_path.as_deref(), Some(alpha.as_path()));
        drag.row = Some(stale);
    }
    assert_eq!(rt.state.drop_row(), Some(alpha_first));
    assert_eq!(
        rt.state.drop_row(),
        Some(alpha_first),
        "the cached rescan answers the repeat"
    );

    let reversed: Vec<_> = (0..rt.state.listing.len())
        .rev()
        .map(|i| {
            let entry = rt.state.listing.row(i).expect("a shown row");
            let mut row = crate::app::Entry::fixture(&entry.name, entry.is_dir);
            row.path = entry.path.clone();
            row
        })
        .collect();
    rt.state.listing.adopt(reversed);
    let alpha_last = index_of(&rt.state, &alpha).expect("alpha survives the re-adopt");
    assert_ne!(alpha_last, alpha_first, "the re-adopt moved alpha");
    assert_eq!(
        rt.state.drop_row(),
        Some(alpha_last),
        "the version bump on adopt invalidates the cached scan"
    );

    rt.state.config.folders_first = true;
    rt.state.sort = ("name".to_owned(), rune_kit::SortDir::Descending);
    rt.state.sort_entries();
    let alpha_sorted = index_of(&rt.state, &alpha).expect("alpha survives the sort");
    assert_ne!(alpha_sorted, alpha_last, "the sort moved alpha");
    assert_eq!(
        rt.state.drop_row(),
        Some(alpha_sorted),
        "the version bump on sort invalidates the cached scan"
    );

    rt.state.apply_filter();
    assert_eq!(rt.state.drop_row(), index_of(&rt.state, &alpha));
}

#[test]
fn follow_drag_keeps_a_reordered_folder_and_clears_a_row_replaced_by_a_file() {
    fn index_of(app: &crate::app::App, path: &std::path::Path) -> Option<usize> {
        (0..app.listing.len()).find(|&i| app.listing.row(i).is_some_and(|entry| entry.path == path))
    }

    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("f:alpha").expect("the folder row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);

    let alpha = dir.path().join("alpha");
    assert_eq!(
        rt.state
            .file_drag
            .as_ref()
            .and_then(|drag| drag.row_path.as_deref()),
        Some(alpha.as_path())
    );

    let mut rows: Vec<_> = (0..rt.state.listing.len())
        .rev()
        .map(|i| {
            let entry = rt.state.listing.row(i).expect("a shown row");
            let mut row = crate::app::Entry::fixture(&entry.name, entry.is_dir);
            row.path = entry.path.clone();
            row
        })
        .collect();
    rt.state.listing.adopt(rows.clone());
    let alpha_moved = index_of(&rt.state, &alpha).expect("alpha survives the reload");
    rt.frame(0.0);
    {
        let drag = rt.state.file_drag.as_ref().expect("the drag is still held");
        assert_eq!(
            drag.row_path.as_deref(),
            Some(alpha.as_path()),
            "a reordered listing keeps aiming at the same folder"
        );
    }
    assert_eq!(rt.state.drop_row(), Some(alpha_moved));

    for row in &mut rows {
        if row.path == alpha {
            row.is_dir = false;
        }
    }
    rt.state.listing.adopt(rows);
    rt.frame(0.0);
    let drag = rt.state.file_drag.as_ref().expect("the drag is still held");
    assert_eq!(
        drag.row_path, None,
        "a file at the aimed path clears the target"
    );
    assert_eq!(drag.row, None);
    assert_eq!(drag.target_name, None);
    assert_eq!(rt.state.drop_row(), None);
}

#[test]
fn drag_preview_reads_the_first_selected_row_in_view_order() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    rt.state.listing.select_all();
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("f:alpha").expect("the folder row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    let preview = rt.state.drag_preview().expect("a drag preview is shown");
    assert!(
        std::ptr::eq(preview.icon, &rune_kit::glyphs::FOLDER),
        "the first selected row is the folder in view order"
    );

    rt.state.config.folders_first = false;
    rt.state.sort = ("name".to_owned(), rune_kit::SortDir::Descending);
    rt.state.sort_entries();
    let preview = rt
        .state
        .drag_preview()
        .expect("a drag preview is still shown");
    assert!(
        std::ptr::eq(preview.icon, &rune_kit::glyphs::FILE),
        "the preview follows the first selected row after a re-sort"
    );
}

#[test]
fn resolve_transfer_reads_the_first_selected_row_not_the_first_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    // A press left held: the drag exists (no copy/move key held), which is all
    // resolve_transfer reads besides the listing.
    let (x, y) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    assert!(rt.state.file_drag.is_some(), "the press starts a drag");

    let home = dir.path().join("home.txt");
    fs::write(&home, "home").unwrap();
    let other_home = dir.path().join("other.txt");
    fs::write(&other_home, "other").unwrap();
    // A source on another volume than the destination folder: on unix /dev/null
    // lives on its own device; on windows a root on another drive letter than
    // the destination's is another volume by spelling.
    #[cfg(unix)]
    let foreign = PathBuf::from("/dev/null");
    #[cfg(windows)]
    let foreign = {
        let dest = dir.path().to_string_lossy();
        let drive = if dest.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("D:")) {
            "C"
        } else {
            "D"
        };
        PathBuf::from(format!(r"{drive}:\foreign.txt"))
    };
    #[cfg(not(any(unix, windows)))]
    let foreign = PathBuf::from("foreign/home.txt");
    let row = |name: &str, path: PathBuf| {
        let mut entry = crate::app::Entry::fixture(name, false);
        entry.path = path;
        entry
    };
    rt.state.listing.adopt(vec![
        row("alpha", home.clone()),
        row("bravo", foreign),
        row("charlie", other_home),
    ]);
    let destination = dir.path().to_path_buf();

    // bravo is first selected (alpha, on the destination's volume, is not
    // selected; charlie, also home-volume, is selected after it): only bravo's
    // volume makes this a copy.
    rt.state.listing.select_only("f:bravo");
    rt.state.listing.toggle("f:charlie");
    {
        let drag = rt
            .state
            .file_drag
            .as_ref()
            .expect("the press starts a drag");
        assert_eq!(
            rt.state.resolve_transfer(drag, &destination, false),
            crate::app::Transfer::Copy,
            "the first selected row is bravo, on another volume"
        );
    }

    // Control: with alpha first selected instead, the same remainder of the
    // selection and the same destination move.
    rt.state.listing.select_only("f:alpha");
    rt.state.listing.toggle("f:charlie");
    {
        let drag = rt
            .state
            .file_drag
            .as_ref()
            .expect("the press starts a drag");
        assert_eq!(
            rt.state.resolve_transfer(drag, &destination, false),
            crate::app::Transfer::Move,
            "the first selected row is alpha, on this volume"
        );
    }
}

#[test]
fn a_drag_onto_a_sidebar_place_moves_the_selection_there() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let destination = dir.path().join("moved");
    fs::create_dir(&destination).unwrap();
    let rect = [20.0, 620.0, 180.0, 40.0];
    rt.state.places_at.insert(
        "test-place".to_owned(),
        crate::app::PlaceAt {
            rect,
            path: Some(destination.clone()),
            section: crate::places::Section::Favourites,
            index: 0,
        },
    );

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(rect[0] + 40.0, rect[1] + 20.0);
    rt.frame(0.05);
    assert_eq!(rt.state.drop_place(), Some("test-place"));
    rt.pointer_up(rect[0] + 40.0, rect[1] + 20.0);
    rt.frame(0.1);

    assert!(destination.join("file2.txt").exists());
    assert!(!dir.path().join("file2.txt").exists());
}

#[test]
fn the_name_is_the_handle_and_the_space_past_it_is_canvas() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);

    let (name, _) = rt.presented("name-f:file2.txt").expect("the name is drawn");
    let right = name[0] + name[2];
    let y = name[1] + name[3] * 0.5;
    let cell_right =
        rt.state.rows_view[0] + rt.state.rows_view[2] - rt.state.size_width - rt.state.date_width;
    assert!(
        right + 40.0 < cell_right,
        "the name leaves blank column after it: {right} + 40 against {cell_right}"
    );

    rt.state.select_id("f:notes.md");
    rt.frame(0.05);
    let blank = right + 20.0;
    rt.pointer_down(blank, y);
    rt.frame(0.05);
    rt.pointer_move(blank, y + crate::app::ROW_HEIGHT);
    rt.frame(0.05);
    assert!(
        rt.state.file_drag.is_none(),
        "the blank space picks nothing up"
    );
    assert!(rt.state.marquee.is_some(), "it draws a box instead");
    assert!(rt.find("drag-badge").is_none(), "nothing is dragged");
    rt.pointer_up(blank, y + crate::app::ROW_HEIGHT);
    rt.frame(0.1);
    assert!(
        dir.path().join("file2.txt").is_file(),
        "the file stayed where it was"
    );

    rt.pointer_down(right + 3.0, y);
    rt.frame(0.05);
    rt.pointer_move(right + 63.0, y);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging),
        "3 points past the name still picks the row up"
    );
    rt.pointer_up(right + 63.0, y);
    rt.frame(0.1);
    assert!(dir.path().join("file2.txt").is_file(), "and moved nothing");
}

#[test]
fn a_drag_that_comes_back_to_its_start_is_a_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x, y) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x + 60.0, y + 60.0);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging),
        "the press became a drag"
    );

    rt.pointer_move(x + 1.0, y + 1.0);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| !drag.dragging),
        "coming back to the press releases the drag it armed"
    );
    assert!(rt.find("drag-badge").is_none(), "nothing is carried");
    rt.pointer_up(x + 1.0, y + 1.0);
    rt.frame(0.1);

    assert!(dir.path().join("file2.txt").is_file(), "no file moved");
    assert_eq!(rt.state.listing.focused(), Some("f:file2.txt"));
    assert_eq!(rt.state.selection_len(), 1);
}

/// The platform's copy key held during a drag: Option on macOS, Ctrl elsewhere.
fn copy_key() -> Mods {
    #[cfg(target_os = "macos")]
    {
        Mods {
            alt: true,
            ..Mods::default()
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }
}

fn badge_text(rt: &rune::Runtime<crate::app::App>) -> Option<String> {
    rt.elements()
        .into_iter()
        .filter(|e| e.path.contains("drag-badge"))
        .filter_map(|e| e.text)
        .next()
}

#[test]
fn holding_the_copy_key_mid_drag_turns_a_move_into_a_copy() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    let (x1, y1) = rt.find("f:alpha").expect("the folder row is on screen");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.file_drag.as_ref().map(|drag| drag.op),
        Some(crate::app::Transfer::Move),
        "a plain drag on the same volume moves"
    );
    assert_eq!(
        badge_text(&rt).as_deref(),
        Some("Move “file2.txt” to “alpha”")
    );

    rt.physical_input(PhysicalInput::Modifiers(copy_key()));
    rt.pointer_move(x1, y1 + 1.0);
    rt.frame(0.05);
    assert_eq!(
        rt.state.file_drag.as_ref().map(|drag| drag.op),
        Some(crate::app::Transfer::Copy),
        "the copy key held mid-drag turns the move into a copy"
    );
    assert_eq!(
        badge_text(&rt).as_deref(),
        Some("Copy “file2.txt” to “alpha”"),
        "the badge says what the release would do"
    );

    // The copy key is still held when the button comes up: the release resolves Copy.
    rt.pointer_up(x1, y1 + 1.0);
    rt.frame(0.1);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));

    assert!(dir.path().join("alpha").join("file2.txt").exists());
    assert!(
        dir.path().join("file2.txt").exists(),
        "a copy leaves the original where it was"
    );
    assert!(rt.state.error.is_none());
}

#[test]
fn dropping_a_row_on_a_mounted_drive_copies_it_there() {
    let dir = fixture();
    let mount = dir.path().join("stick");
    fs::create_dir(&mount).unwrap();
    let mut app = app(&dir);
    app.drives = crate::drives::Drives::fixed(vec![drive("stick", Some(mount.clone()))]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (x1, y1) = rt
        .find("drive-volume:stick")
        .expect("the mounted drive is on screen");
    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.drop_drive(), Some("volume:stick"));
    assert_eq!(
        rt.state.file_drag.as_ref().map(|drag| drag.op),
        Some(crate::app::Transfer::Copy),
        "a drive is another volume: the drop copies"
    );

    rt.pointer_up(x1, y1);
    rt.frame(0.1);

    assert!(
        mount.join("file2.txt").exists(),
        "the copy landed on the drive"
    );
    assert!(
        dir.path().join("file2.txt").exists(),
        "the original stayed home"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn dropping_a_row_on_an_unmounted_drive_does_nothing() {
    let dir = fixture();
    let mut app = app(&dir);
    app.drives = crate::drives::Drives::fixed(vec![drive("stick", None)]);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (x1, y1) = rt
        .find("drive-volume:stick")
        .expect("the unmounted drive is on screen");
    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_drive(),
        None,
        "an unmounted drive takes no drop"
    );

    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(dir.path().join("file2.txt").exists());
}

#[test]
fn a_copy_drop_on_an_unmounted_volume_place_lands_nothing() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n}\n",
    )
    .unwrap();
    let mut app = app(&dir);
    app.places = crate::places::Places::at(file);
    app.drives = crate::drives::Drives::fixed(vec![crate::drives::Drive {
        id: "volume:stick".to_owned(),
        name: "Stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: None,
        kind: crate::drives::DriveKind::Storage,
    }]);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    let (x1, y1) = rt
        .find("place-volume:stick")
        .expect("the unmounted volume place is on screen");
    let before = {
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_place(),
        None,
        "an unmounted volume place takes no center drop"
    );
    rt.physical_input(PhysicalInput::Modifiers(copy_key()));
    rt.pointer_move(x1, y1 + 1.0);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_place(),
        None,
        "the copy key does not aim the drop at the current folder"
    );
    rt.pointer_up(x1, y1 + 1.0);
    rt.frame(0.1);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));

    assert!(
        dir.path().join("file2.txt").exists(),
        "the original stayed put"
    );
    let after = {
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    assert_eq!(after, before, "nothing was copied into the current folder");
}

#[test]
fn dropping_a_row_on_a_file_place_lands_in_its_folder() {
    let dir = fixture();
    let inner = dir.path().join("alpha").join("inner.txt");
    fs::write(&inner, "inside").unwrap();
    let mut app = app(&dir);
    assert!(
        app.places
            .insert(crate::places::Section::Favourites, 0, &[inner], &app.drives)
    );
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    let rect = place_rect(&rt, "place-file");
    let (x1, y1) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    rt.pointer_up(x1, y1);
    rt.frame(0.1);

    assert!(
        dir.path().join("alpha").join("file2.txt").exists(),
        "the drop landed in the file place's folder, as opening the place does"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn dropping_a_row_on_an_ancestor_crumb_moves_it_up() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();
    let mut app = app(&dir);
    app.navigate(dir.path().join("alpha"));
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    let root = dir.path().to_path_buf();
    let rect = rt.state.crumbs_at[&root];
    let (x1, y1) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);

    click(&mut rt, "f:inner.txt");
    let (x0, y0) = name_point(&rt, "f:inner.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(rt.state.drop_crumb(), Some(root.as_path()));

    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(
        root.join("inner.txt").exists(),
        "the file moved up to the crumb's folder"
    );
    assert!(!dir.path().join("alpha").join("inner.txt").exists());
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

// The insert offer exists only behind a real engine: the stub pane (built without the
// `terminal` feature since #46) never accepts input, so a resting drag over it is
// re-validated as not terminal-targeted and this test can only pass engine-on.
#[cfg(feature = "terminal")]
#[test]
fn dropping_a_row_on_the_terminal_types_its_path_and_moves_nothing() {
    let dir = fixture();
    let mut app = app(&dir);
    // A shell can only start behind the pane once the window's waker is armed.
    crate::app::setup(&mut app, std::sync::Arc::new(|| {}) as rune::Waker);
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    let rect = rt.state.terminal_at.expect("the pane's rect is recorded");
    let (x1, y1) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);

    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.terminal),
        "the pane is the target"
    );
    assert_eq!(badge_text(&rt).as_deref(), Some("Insert “file2.txt” path"));

    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(dir.path().join("file2.txt").exists(), "nothing moved");
    assert!(rt.state.term.is_open(), "the pane stays open");
    assert!(rt.state.error.is_none());
}

#[test]
fn an_empty_folder_answers_a_right_click_with_the_folder_menu() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);
    assert!(
        rt.state.rows_view[2] > 0.0,
        "the empty view is the rows_view"
    );

    let (x, y) = rt.find("empty").expect("the empty state is on screen");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    assert!(
        rt.state.empty_menu.is_some(),
        "the folder's own menu opens over an empty folder, as it does over rows"
    );
}

/// A file in a second folder, as another app's drag would carry it. The TempDir rides along
/// so the file outlives the drop.
fn outside_file() -> (tempfile::TempDir, PathBuf) {
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("incoming.txt");
    fs::write(&path, "from outside").unwrap();
    (outside, path)
}

#[test]
fn files_dropped_from_another_app_land_in_the_folder_row_they_fall_on() {
    let dir = fixture();
    let (_outside, incoming) = outside_file();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = rt.find("f:alpha").expect("the folder row is on screen");

    rt.drag_files_with(
        vec![incoming.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
    );
    rt.frame(0.05);
    assert_eq!(
        rt.state.ext_drop_row.as_deref(),
        Some("f:alpha"),
        "the folder row highlights under an outside drag"
    );

    rt.drop_files_with(
        vec![incoming.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Copy),
    );
    rt.frame(0.1);

    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("incoming.txt")).unwrap(),
        "from outside"
    );
    assert!(
        incoming.exists(),
        "a copy drop leaves the original in the other app"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn files_dropped_from_another_app_into_empty_space_land_in_the_folder_on_screen() {
    let dir = fixture();
    let (_outside, incoming) = outside_file();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files(vec![incoming.clone()], Some(at));
    rt.frame(0.1);

    assert!(dir.path().join("incoming.txt").exists());
    assert!(incoming.exists(), "the default operation copies");
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn a_move_drop_from_another_app_takes_the_original_with_it() {
    let dir = fixture();
    let (_outside, incoming) = outside_file();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files_with(
        vec![incoming.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);

    assert!(dir.path().join("incoming.txt").exists());
    assert!(!incoming.exists(), "a move drop removes the original");
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn a_drop_whose_name_is_taken_numbers_the_arrival_instead_of_overwriting() {
    let dir = fixture();
    fs::write(dir.path().join("incoming.txt"), "already here").unwrap();
    let (_outside, incoming) = outside_file();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files(vec![incoming], Some(at));
    rt.frame(0.1);

    assert_eq!(
        fs::read_to_string(dir.path().join("incoming.txt")).unwrap(),
        "already here"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("incoming copy.txt")).unwrap(),
        "from outside"
    );
}

#[test]
fn a_rows_picture_is_a_drag_out_handle_that_still_selects_on_a_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);

    let (row, _) = rt.presented("f:file2.txt").expect("the row is on screen");
    let icon = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.drag_out
                && e.rect[0] >= row[0]
                && e.rect[0] + e.rect[2] <= row[0] + 60.0
                && e.rect[1] >= row[1]
                && e.rect[1] < row[1] + row[3]
        })
        .expect("the row's picture is a drag-out element");
    let (x, y) = (
        icon.rect[0] + icon.rect[2] * 0.5,
        icon.rect[1] + icon.rect[3] * 0.5,
    );

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:file2.txt"),
        "a press that never becomes a drag still selects, as any press on the row does"
    );
}

#[test]
fn a_drag_out_carries_the_selection_or_the_pressed_row_alone() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:notes.md");
    app.sync_focus();

    let carried = app
        .drag_out_item("f:file2.txt")
        .expect("a selected row offers a drag")
        .paths()
        .to_vec();
    assert_eq!(
        carried.len(),
        2,
        "pressed inside the selection carries it all"
    );

    let pressed = app
        .drag_out_item("f:file10.txt")
        .expect("an unselected row offers itself")
        .paths()
        .to_vec();
    assert_eq!(pressed, vec![dir.path().join("file10.txt")]);
}

#[test]
fn a_moved_drag_out_with_cached_listing_identities_removes_unchanged_file_and_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:alpha");
    app.sync_focus();

    app.drag_out_item("f:file2.txt")
        .expect("the selected rows offer a drag");
    app.begin_external_drag("f:file2.txt");
    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);

    assert!(
        !dir.path().join("file2.txt").exists(),
        "the unchanged file's cached identity lets cleanup remove it"
    );
    assert!(
        !dir.path().join("alpha").exists(),
        "the unchanged folder's cached identity lets cleanup remove it"
    );
    assert!(app.error.is_none(), "no error: {:?}", app.error);
}

#[cfg(unix)]
#[test]
fn a_replacement_after_the_listing_was_read_survives_a_moved_cleanup() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    let source = dir.path().join("file2.txt");
    let moved_aside = dir.path().join("original-aside.txt");
    fs::rename(&source, &moved_aside).unwrap();
    fs::write(&source, "replacement").unwrap();

    app.drag_out_item("f:file2.txt")
        .expect("the listed row still offers a drag");
    app.begin_external_drag("f:file2.txt");
    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);

    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "replacement",
        "a cached identity from the old listing must not delete a replacement"
    );
    assert!(moved_aside.exists(), "the original is untouched");
    assert!(app.error.is_none(), "no error: {:?}", app.error);
}

#[cfg(unix)]
#[test]
fn a_moved_drag_out_removes_an_unchanged_symlink_through_its_own_identity() {
    let dir = fixture();
    let target = dir.path().join("file2.txt");
    let link = dir.path().join("link-to-file.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let mut app = app(&dir);
    app.select_id("f:link-to-file.txt");

    app.drag_out_item("f:link-to-file.txt")
        .expect("the symlink row offers a drag");
    app.begin_external_drag("f:link-to-file.txt");
    app.finish_external_drag("f:link-to-file.txt", rune::DragOutcome::Moved);

    assert!(
        fs::symlink_metadata(&link).is_err(),
        "the unchanged symlink is removed through its own fallback identity"
    );
    assert!(target.exists(), "the symlink's target is untouched");
    assert!(app.error.is_none(), "no error: {:?}", app.error);
}

#[test]
fn begin_external_drag_publishes_the_payload_snapshot_not_the_current_selection() {
    // The payload fixes the exported set when Rune asks for it (the drag threshold);
    // queued actions may change the selection before the drag-start action runs, so
    // `begin_external_drag` must publish that snapshot to sibling windows, not a
    // fresh resolution of whatever is selected by then.
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:notes.md");
    app.sync_focus();

    let snapshot = app
        .drag_out_item("f:file2.txt")
        .expect("a selected row offers a drag")
        .paths()
        .to_vec();
    assert_eq!(
        snapshot.len(),
        2,
        "set A is the pressed row and its selection"
    );

    // A sibling window never started this drag: it can only recognise the drag
    // through the published own-drag record.
    let sibling = super::helpers::app(&dir);
    assert!(!sibling.own_session());

    // The selection moves on to set B before the drag-start action runs.
    app.select_id("f:file10.txt");
    app.begin_external_drag("f:file2.txt");

    assert!(
        sibling.own_session_for(&snapshot),
        "the sibling recognises the payload snapshot's paths"
    );
    assert!(
        !sibling.own_session_for(&[dir.path().join("file10.txt")]),
        "the sibling does not recognise the later selection"
    );

    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Copied);
}

#[test]
fn a_moved_drag_out_removes_the_originals_a_copy_leaves_them() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    // Each outcome answers a drag-out session begun on this row.
    app.own_drag_pressed = Some("f:file2.txt".to_owned());
    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Copied);
    assert!(dir.path().join("file2.txt").exists());

    app.own_drag_pressed = Some("f:file2.txt".to_owned());
    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(
        !dir.path().join("file2.txt").exists(),
        "the target moved the files, so the source's originals go away"
    );
}

#[test]
fn a_moved_outcome_after_a_self_drop_that_left_the_files_does_not_delete_them() {
    // The data-loss shape: an icon drag dropped back on this window under the move
    // operation, onto the folder the file already sits in. The transfer no-ops, the session
    // still ends Moved, and the source-side cleanup must leave the file standing.
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);
    let source = dir.path().join("file2.txt");
    let at = empty_space(&rt);

    rt.state.own_drag_out = true;
    rt.state.own_drag_pressed = Some("f:file2.txt".to_owned());
    rt.drop_files_with(
        vec![source.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);
    assert!(source.exists(), "the self-drop moved nothing");

    rt.state
        .finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(
        source.exists(),
        "the moved cleanup left the skipped original standing"
    );
}

#[test]
fn dropping_a_row_on_a_busy_drive_does_nothing() {
    let dir = fixture();
    let mount = dir.path().join("stick");
    fs::create_dir(&mount).unwrap();
    let mut app = app(&dir);
    app.drives = crate::drives::Drives::fixed(vec![drive("stick", Some(mount.clone()))])
        .fixed_busy("volume:stick", crate::drives::DriveAction::Unmount);
    let mut rt = runtime(app);
    rt.frame(0.0);

    let (x1, y1) = rt
        .find("drive-volume:stick")
        .expect("the busy drive is on screen");
    click(&mut rt, "f:file2.txt");
    let (x0, y0) = name_point(&rt, "f:file2.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_drive(),
        None,
        "a drive on its way out takes no drop"
    );
    rt.pointer_up(x1, y1);
    rt.frame(0.1);
    assert!(!mount.join("file2.txt").exists());
    assert!(dir.path().join("file2.txt").exists());
}

#[test]
fn an_own_drag_dropped_on_a_places_edge_adds_the_place_and_keeps_the_file() {
    // The edge band inserts a place instead of transferring: the session still ends under
    // a negotiated Move, and the cleanup must not delete the originals it just bookmarked.
    let dir = fixture();
    let mut app = app(&dir);
    assert!(app.places.insert(
        crate::places::Section::Favourites,
        0,
        &[dir.path().join("alpha")],
        &app.drives
    ));
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);
    let rect = place_rect(&rt, "place-folder");
    let edge = (rect[0] + 40.0, rect[1] + 2.0);
    let source = dir.path().join("file2.txt");

    rt.state.own_drag_out = true;
    rt.state.own_drag_pressed = Some("f:file2.txt".to_owned());
    rt.state.select_id("f:file2.txt");
    rt.drag_files_with(
        vec![source.clone()],
        Some(edge),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
    );
    // A few frames for the hover to establish the target before the drop lands, as a real
    // drag's travel does.
    for _ in 0..5 {
        rt.frame(0.05);
    }
    rt.drop_files_with(
        vec![source.clone()],
        Some(edge),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);
    assert!(
        rt.state
            .places
            .places(crate::places::Section::Favourites)
            .iter()
            .any(|place| place.path == source),
        "the edge drop inserted the file as a place"
    );

    rt.state
        .finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(source.exists(), "inserting a place deleted nothing");
}

#[test]
fn a_drop_left_standing_in_another_window_survives_the_moved_cleanup() {
    // The drop lands in a window that never started the drag (own_drag_out false there):
    // its left-behind record is process-wide, so the source window's cleanup still spares
    // the file the other window skipped. Two App instances on this thread carry the two
    // halves, so the record can reach the source window only through the shared record —
    // a single instance would agree with itself and prove nothing.
    let dir = fixture();
    let source = dir.path().join("file2.txt");

    // The source window starts the drag session and exports the file.
    let mut source_rt = runtime(app(&dir));
    source_rt.frame(0.0);
    source_rt.frame(0.1);
    source_rt.state.select_id("f:file2.txt");
    source_rt.state.begin_external_drag("f:file2.txt");

    // The receiving window: no own session, a same-folder move drop that no-ops.
    let mut receiver_rt = runtime(app(&dir));
    receiver_rt.frame(0.0);
    receiver_rt.frame(0.1);
    let at = empty_space(&receiver_rt);
    receiver_rt.drop_files_with(
        vec![source.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Move),
    );
    receiver_rt.frame(0.1);
    assert!(source.exists());

    // The source window's session ends.
    source_rt
        .state
        .finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(
        source.exists(),
        "the other window left it standing, and the cleanup believed it"
    );
}

#[test]
fn an_own_drag_from_another_window_dropped_on_a_places_edge_adds_the_place_and_keeps_the_file() {
    // Window A starts the icon drag; window B (this runtime) shows another folder, so
    // the dragged row is not in B's listing at all. B recognises A's drag from the
    // process-wide own-session record: the edge inserts a place instead of transferring
    // the file into the place's folder, as a same-window edge drop does.
    let dir = fixture();
    let mut source_window = app(&dir);
    source_window.select_id("f:file2.txt");
    source_window.begin_external_drag("f:file2.txt");

    let mut app = app(&dir);
    assert!(app.places.insert(
        crate::places::Section::Favourites,
        0,
        &[dir.path().join("alpha")],
        &app.drives
    ));
    app.navigate(dir.path().join("alpha"));
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);
    assert!(!rt.state.own_session(), "B never started this drag");
    assert!(
        rt.state.listing.find("f:file2.txt").is_none(),
        "the dragged row is not in B's listing"
    );
    let rect = place_rect(&rt, "place-folder");
    let edge = (rect[0] + 40.0, rect[1] + 2.0);
    let source = dir.path().join("file2.txt");
    let ops = rune::DragOperations::COPY | rune::DragOperations::MOVE;

    rt.drag_files_with(vec![source.clone()], Some(edge), Mods::default(), ops);
    for _ in 0..5 {
        rt.frame(0.05);
    }
    rt.drop_files_with(
        vec![source.clone()],
        Some(edge),
        Mods::default(),
        ops,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);

    assert!(
        rt.state
            .places
            .places(crate::places::Section::Favourites)
            .iter()
            .any(|place| place.path == source),
        "the edge drop inserted the file as a place"
    );
    assert!(
        !dir.path().join("alpha").join("file2.txt").exists(),
        "nothing was transferred into the place's folder"
    );
    assert!(source.exists());

    // A's session ends under the negotiated Move: inserting the place in B must not
    // let A's moved cleanup delete the original.
    source_window.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(source.exists(), "inserting a place deleted nothing");
}

#[test]
fn an_own_drag_from_another_window_dropped_on_an_unmounted_volumes_edge_adds_the_place_and_keeps_the_file()
 {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("places.kdl");
    fs::write(
        &file,
        "favourites {\n    place \"volume:stick\" name=\"Stick\" path=\"/nonexistent/old-stick\"\n}\n",
    )
    .unwrap();
    let mut source_window = app(&dir);
    source_window.select_id("f:file2.txt");
    source_window.begin_external_drag("f:file2.txt");

    let mut app = app(&dir);
    app.places = crate::places::Places::at(file);
    app.drives = crate::drives::Drives::fixed(vec![crate::drives::Drive {
        id: "volume:stick".to_owned(),
        name: "Stick".to_owned(),
        device: "/dev/stick".to_owned(),
        mountpoint: None,
        kind: crate::drives::DriveKind::Storage,
    }]);
    app.navigate(dir.path().join("alpha"));
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);
    let (rect, _) = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("place-volume:stick"))
        .map(|e| (e.rect, ()))
        .expect("the unmounted volume place is in B's sidebar");
    let edge = (rect[0] + 40.0, rect[1] + 2.0);
    let source = dir.path().join("file2.txt");
    let ops = rune::DragOperations::COPY | rune::DragOperations::MOVE;

    rt.drag_files_with(vec![source.clone()], Some(edge), Mods::default(), ops);
    for _ in 0..5 {
        rt.frame(0.05);
    }
    rt.drop_files_with(
        vec![source.clone()],
        Some(edge),
        Mods::default(),
        ops,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);

    assert!(
        rt.state
            .places
            .places(crate::places::Section::Favourites)
            .iter()
            .any(|place| place.path == source),
        "the edge drop inserted the file as a place"
    );
    assert!(
        !dir.path().join("alpha").join("file2.txt").exists(),
        "nothing was transferred into the current folder"
    );
    assert!(source.exists());

    source_window.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    assert!(source.exists(), "inserting a place deleted nothing");
}

#[test]
fn an_own_drag_from_another_window_gets_own_feedback_here() {
    // The receiving window resolves a sibling window's drag as Sheath's own — by
    // volume, and by the drive-copy rule — instead of the platform default an alien
    // drag gets, and the record ends with the source window's session.
    let dir = fixture();
    let mount = dir.path().join("stick");
    fs::create_dir(&mount).unwrap();
    let mut source_window = app(&dir);
    source_window.select_id("f:file2.txt");
    source_window.begin_external_drag("f:file2.txt");

    let mut app = app(&dir);
    app.drives = crate::drives::Drives::fixed(vec![drive("stick", Some(mount.clone()))]);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);
    assert!(!rt.state.own_session(), "B never started this drag");
    let source = dir.path().join("file2.txt");
    let ops = rune::DragOperations::COPY | rune::DragOperations::MOVE;
    let at_alpha = rt.find("f:alpha").expect("the folder row is on screen");

    // Same volume, no modifier: own semantics offer a move; the alien default copies.
    rt.drag_files_with(vec![source.clone()], Some(at_alpha), Mods::default(), ops);
    rt.frame(0.05);
    assert_eq!(
        rt.drop_feedback().and_then(|feedback| feedback.operation()),
        Some(rune::DragOperation::Move),
        "a sibling window's own drag resolves by volume here"
    );
    rt.drag_files_leave();
    rt.frame(0.05);

    // A drive copies even on the same volume, where the volume rule alone would move.
    let at_drive = rt
        .find("drive-volume:stick")
        .expect("the mounted drive is on screen");
    rt.drag_files_with(vec![source.clone()], Some(at_drive), Mods::default(), ops);
    rt.frame(0.05);
    assert_eq!(
        rt.drop_feedback().and_then(|feedback| feedback.operation()),
        Some(rune::DragOperation::Copy),
        "the drive-copy rule applies to a sibling window's drag too"
    );
    rt.drag_files_leave();
    rt.frame(0.05);

    // The source window's session ending clears the record: the same paths dragged
    // again are an alien drag and fall back to the platform default.
    source_window.finish_external_drag("f:file2.txt", rune::DragOutcome::Copied);
    rt.drag_files_with(vec![source.clone()], Some(at_alpha), Mods::default(), ops);
    rt.frame(0.05);
    assert_eq!(
        rt.drop_feedback().and_then(|feedback| feedback.operation()),
        Some(rune::DragOperation::Copy),
        "an ended own session lends its semantics to no later drag"
    );
    rt.drag_files_leave();
}

#[test]
fn a_dropped_selection_that_collides_is_refused_and_stays_put() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    fs::write(dir.path().join("alpha").join("file2.txt"), "already here").unwrap();

    click(&mut rt, "f:file2.txt");
    drag_row(&mut rt, "f:file2.txt", "f:alpha");

    assert!(rt.state.error.is_some(), "the refusal is reported");
    assert!(dir.path().join("file2.txt").exists(), "nothing moved");
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("file2.txt")).unwrap(),
        "already here"
    );
}

#[test]
fn an_external_move_onto_a_taken_name_refuses_the_whole_batch() {
    let dir = fixture();
    fs::write(dir.path().join("incoming.txt"), "already here").unwrap();
    let (_outside, incoming) = outside_file();
    let other = _outside.path().join("other.txt");
    fs::write(&other, "other").unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files_with(
        vec![incoming.clone(), other.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Move),
    );
    rt.frame(0.1);

    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("incoming.txt")),
        "the colliding name is reported: {:?}",
        rt.state.error
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("incoming.txt")).unwrap(),
        "already here",
        "nothing was overwritten or numbered for a move"
    );
    assert!(
        !dir.path().join("incoming copy.txt").exists(),
        "a move never numbers its arrivals"
    );
    assert!(
        !dir.path().join("other.txt").exists(),
        "the free-named half of the batch did not land either"
    );
    assert!(
        incoming.exists() && other.exists(),
        "both originals stayed put"
    );
}

#[test]
fn an_external_copy_onto_a_taken_name_numbers_it_and_lands_the_rest() {
    let dir = fixture();
    fs::write(dir.path().join("incoming.txt"), "already here").unwrap();
    let (_outside, incoming) = outside_file();
    let other = _outside.path().join("other.txt");
    fs::write(&other, "other").unwrap();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files_with(
        vec![incoming.clone(), other.clone()],
        Some(at),
        Mods::default(),
        rune::DragOperations::COPY | rune::DragOperations::MOVE,
        Some(rune::DragOperation::Copy),
    );
    rt.frame(0.1);

    assert_eq!(
        fs::read_to_string(dir.path().join("incoming.txt")).unwrap(),
        "already here"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("incoming copy.txt")).unwrap(),
        "from outside",
        "the colliding arrival numbered, as a paste does"
    );
    assert!(
        dir.path().join("other.txt").exists(),
        "the rest of a copy batch lands"
    );
    assert!(
        incoming.exists() && other.exists(),
        "a copy leaves the originals"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[test]
fn an_external_drop_with_a_missing_source_refuses_the_whole_batch() {
    let dir = fixture();
    let (_outside, incoming) = outside_file();
    let missing = _outside.path().join("gone.txt");
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);

    rt.drop_files(vec![incoming.clone(), missing], Some(at));
    rt.frame(0.1);

    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("gone.txt")),
        "the missing source is reported: {:?}",
        rt.state.error
    );
    assert!(
        !dir.path().join("incoming.txt").exists(),
        "nothing lands when a source vanished before the drop"
    );
    assert!(incoming.exists());
}

#[test]
fn a_same_folder_external_drag_offers_a_copy_but_refuses_a_move() {
    let dir = fixture();
    let source = dir.path().join("file2.txt");
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = empty_space(&rt);
    let ops = rune::DragOperations::COPY | rune::DragOperations::MOVE;

    // The default operation copies: offered even though the file already sits here, and
    // the drop that follows lands a numbered duplicate beside it.
    rt.drag_files_with(vec![source.clone()], Some(at), Mods::default(), ops);
    rt.frame(0.05);
    assert_eq!(
        rt.drop_feedback().and_then(|feedback| feedback.operation()),
        Some(rune::DragOperation::Copy),
        "a same-folder copy is offered"
    );
    rt.drop_files_with(
        vec![source.clone()],
        Some(at),
        Mods::default(),
        ops,
        Some(rune::DragOperation::Copy),
    );
    rt.frame(0.1);
    assert!(source.exists(), "the original stayed");
    assert!(
        dir.path().join("file2 copy.txt").exists(),
        "the same-folder copy landed numbered beside it"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);

    // Shift asks for the platform's move: refused outright, nothing negotiated.
    rt.drag_files_with(vec![source.clone()], Some(at), shift(), ops);
    rt.frame(0.05);
    assert_eq!(
        rt.drop_feedback().and_then(|feedback| feedback.operation()),
        None,
        "a same-folder move is refused"
    );
}

#[test]
fn a_copy_drag_onto_the_current_folders_crumb_duplicates_in_place() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();
    let mut app = app(&dir);
    app.navigate(dir.path().join("alpha"));
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.frame(0.1);

    let own = dir.path().join("alpha");
    let rect = rt.state.crumbs_at[&own];
    let (x1, y1) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);

    click(&mut rt, "f:inner.txt");
    let (x0, y0) = name_point(&rt, "f:inner.txt");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_crumb(),
        None,
        "a plain drag onto its own folder aims at nothing"
    );

    rt.physical_input(PhysicalInput::Modifiers(copy_key()));
    rt.pointer_move(x1, y1 + 1.0);
    rt.frame(0.05);
    assert_eq!(
        rt.state.drop_crumb(),
        Some(own.as_path()),
        "the copy key makes the current folder a target"
    );
    assert_eq!(
        rt.state.file_drag.as_ref().map(|drag| drag.op),
        Some(crate::app::Transfer::Copy)
    );

    rt.pointer_up(x1, y1 + 1.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);

    assert!(
        own.join("inner.txt").exists(),
        "a same-folder copy leaves the original"
    );
    assert!(
        own.join("inner copy.txt").exists(),
        "and lands a numbered duplicate beside it"
    );
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);
}

#[cfg(unix)]
#[test]
fn an_external_drop_into_a_readonly_folder_refuses_before_landing_anything() {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture();
    let destination = dir.path().join("alpha");
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o500)).unwrap();
    let (_outside, incoming) = outside_file();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let at = rt.find("f:alpha").expect("the folder row is on screen");

    rt.drop_files(vec![incoming.clone()], Some(at));
    rt.frame(0.1);
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o700)).unwrap();

    assert!(
        !destination.join("incoming.txt").exists(),
        "nothing landed in the readonly folder"
    );
    assert!(incoming.exists(), "the original stayed put");
    assert!(
        rt.state.error.is_some(),
        "the refusal is reported: {:?}",
        rt.state.error
    );
}

#[cfg(unix)]
#[test]
fn a_failed_source_removal_after_a_moved_drag_out_is_reported() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = fixture();
    if fs::metadata(dir.path()).unwrap().uid() == 0 {
        // Root bypasses the folder's mode bits, so the removal cannot be made to fail.
        return;
    }
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.own_drag_pressed = Some("f:file2.txt".to_owned());
    // The folder on screen is unwritable, so the moved cleanup's removal of the
    // original fails — and must be said, not swallowed.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    app.finish_external_drag("f:file2.txt", rune::DragOutcome::Moved);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();

    assert!(dir.path().join("file2.txt").exists(), "the original stands");
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("file2.txt")),
        "the failed removal is reported: {:?}",
        app.error
    );
}

#[test]
fn copying_a_search_hit_onto_its_own_folder_numbers_the_copy() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();
    let mut app = app(&dir);

    app.search.text = "inner".into();
    app.apply_filter();
    app.settle_find();
    let hit = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "inner.txt")
        .map(|entry| entry.id.clone())
        .expect("the deep match is listed");
    app.select_id(&hit);

    // The window's folder is the search root, but the hit's own folder is `alpha`: a copy
    // onto `alpha` is a paste in place for this item and must number, not refuse itself.
    assert!(
        app.copy_selection_into(&dir.path().join("alpha")),
        "the copy lands: {:?}",
        app.error
    );
    assert!(app.error.is_none(), "no error: {:?}", app.error);
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("inner.txt")).unwrap(),
        "inside",
        "the original stays"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("inner copy.txt")).unwrap(),
        "inside",
        "the copy numbered beside the hit"
    );
}

#[cfg(unix)]
#[test]
fn copying_a_listed_file_that_became_a_folder_into_itself_is_refused() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    assert!(
        !app.listing
            .find("f:file2.txt")
            .expect("the file is listed")
            .is_dir,
        "the listing remembers a file"
    );
    let source = dir.path().join("file2.txt");
    fs::remove_file(&source).unwrap();
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("sub")).unwrap();
    let destination = dir.path().join("alias");
    std::os::unix::fs::symlink(source.join("sub"), &destination).unwrap();

    assert!(
        !app.copy_selection_into(&destination),
        "the stale file flag must not skip the containment check"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("can’t copy into itself")),
        "the refusal is reported: {:?}",
        app.error
    );
    assert!(
        !source.join("sub").join("file2.txt").exists(),
        "nothing was copied inside the source"
    );
}

#[test]
fn copying_a_folder_and_a_match_inside_it_copies_once_under_the_folder() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let destination = dir.path().join("beta");
    fs::create_dir(&destination).unwrap();
    let mut app = app(&dir);

    app.search.text = "alpha".into();
    app.apply_filter();
    app.settle_find();
    let folder = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "alpha")
        .map(|entry| entry.id.clone())
        .expect("the folder is listed");
    let note = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "alpha-note.txt")
        .map(|entry| entry.id.clone())
        .expect("the match inside it is listed");
    app.select_id(&folder);
    app.listing.toggle(&note);
    app.sync_focus();

    assert!(
        app.copy_selection_into(&destination),
        "the copy lands whole: {:?}",
        app.error
    );
    assert_eq!(
        fs::read_to_string(destination.join("alpha").join("alpha-note.txt")).unwrap(),
        "inside",
        "the match travelled inside its folder"
    );
    assert!(
        !destination.join("alpha-note.txt").exists(),
        "and did not also copy on its own"
    );
}
