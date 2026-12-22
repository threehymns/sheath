use super::helpers::*;
use crate::app::{
    App, GRID_ROW_HEIGHT, GRID_TOP_MARGIN, Layout, TILE_GAP, TILE_HEIGHT, TILE_WIDTH,
};
use rune::{Key, KeyEvent, Mods, PhysicalInput, WheelEvent};
use rune_kit::SortDir;
use std::fs;

#[test]
fn a_layout_that_came_with_the_folder_lands_without_a_fade() {
    let dir = fixture();
    let alpha = dir.path().join("alpha");
    let mut app = app(&dir);
    app.views.set(
        &alpha,
        crate::rules::Resolved {
            layout: Some(Layout::Grid),
            ..Default::default()
        },
    );

    app.navigate(alpha);
    assert_eq!(app.layout, Layout::Grid);
    assert!(app.layout_cut, "the folder's own layout lands at once");

    app.toggle_layout();
    assert_eq!(app.layout, Layout::List);
    assert!(!app.layout_cut);
}

#[test]
fn the_toolbar_switches_between_the_list_and_the_grid() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    assert_eq!(rt.state.layout, Layout::List);
    assert!(
        rt.find("header").is_some(),
        "the list has its column header"
    );

    click(&mut rt, "toggle-layout");
    assert_eq!(rt.state.layout, Layout::Grid);
    assert!(rt.find("file-grid").is_some(), "the grid is on screen");
    assert!(rt.find("header").is_none(), "the grid has no column header");
    assert!(
        rt.find("f:notes.md").is_some(),
        "the file has a tile on screen"
    );

    click(&mut rt, "toggle-layout");
    assert_eq!(rt.state.layout, Layout::List);
    assert!(rt.find("file-grid").is_none());
    assert!(rt.find("header").is_some());
}

#[test]
fn clicking_a_tile_selects_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    click(&mut rt, "f:notes.md");
    assert_eq!(rt.state.listing.focused(), Some("f:notes.md"));
    assert_eq!(rt.state.selection_len(), 1);
    assert_eq!(rt.state.cwd, dir.path(), "a single click doesn't open it");
}

#[test]
fn arrow_keys_walk_the_grid_by_tile_and_by_row() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let columns = rt.state.grid_columns();
    assert!(columns > 1, "the window fits several tiles across");
    let key = |rt: &mut rune::Runtime<App>, key, mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(1.0 / 60.0);
    };

    click(&mut rt, "f:file00.txt");
    key(&mut rt, Key::Home, Mods::default());
    assert_eq!(rt.state.listing.focused(), Some("f:file00.txt"));

    for _ in 0..2 {
        key(&mut rt, Key::Right, Mods::default());
    }
    assert_eq!(rt.state.listing.focused(), Some("f:file02.txt"));

    key(&mut rt, Key::Down, Mods::default());
    let below = (2 + columns).min(23);
    assert_eq!(
        rt.state.listing.focused(),
        Some(format!("f:file{below:02}.txt").as_str()),
        "Down moves a grid row, not a list row"
    );

    key(&mut rt, Key::Up, shift());
    let up = (below as isize - columns as isize).clamp(0, 23) as usize;
    let expected: Vec<String> = (up.min(below)..=up.max(below))
        .map(|i| format!("f:file{i:02}.txt"))
        .collect();
    assert_eq!(
        rt.state.selected_ids(),
        expected,
        "Shift+Up selects the range in row order, not a box"
    );
}

#[test]
fn shift_clicking_tiles_selects_a_plain_range() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let columns = rt.state.grid_columns();
    assert!(columns > 2, "the window fits several tiles across");
    let to = columns + 2;
    click(&mut rt, "f:file00.txt");
    click_with(&mut rt, &format!("f:file{to:02}.txt"), shift());
    let expected: Vec<String> = (0..=to).map(|i| format!("f:file{i:02}.txt")).collect();
    assert_eq!(
        rt.state.selected_ids(),
        expected,
        "Shift-click selects the tiles in order, not the box around them"
    );
}

#[test]
fn ctrl_shift_clicking_tiles_adds_a_plain_range() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let columns = rt.state.grid_columns();
    assert!(columns > 2, "the window fits several tiles across");
    let to = columns + 2;
    click(&mut rt, "f:file01.txt");
    click_with(&mut rt, "f:file03.txt", shift());
    click_with(&mut rt, &format!("f:file{to:02}.txt"), control_shift());
    let expected: Vec<String> = (1..=to).map(|i| format!("f:file{i:02}.txt")).collect();
    assert_eq!(
        rt.state.selected_ids(),
        expected,
        "Ctrl+Shift+click adds the range in order and keeps what was selected"
    );
}

#[test]
fn dragging_a_tile_onto_a_folder_tile_moves_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    click(&mut rt, "f:file2.txt");
    // The tile's name, not its picture: the picture is the drag-out handle.
    let (rect, _) = rt.presented("f:file2.txt").expect("the file tile");
    let (x0, y0) = (rect[0] + rect[2] * 0.5, rect[1] + rect[3] - 6.0);
    let (x1, y1) = rt.find("f:alpha").expect("the folder tile");
    rt.pointer_down(x0, y0);
    rt.frame(0.05);
    rt.pointer_move(x1, y1);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging),
        "the press became a drag"
    );
    assert_eq!(
        rt.state.drop_row(),
        Some(0),
        "the folder tile is the target"
    );
    rt.pointer_up(x1, y1);
    rt.frame(0.1);

    assert!(dir.path().join("alpha").join("file2.txt").exists());
    assert!(!dir.path().join("file2.txt").exists());
    assert!(rt.state.error.is_none());
}

#[test]
fn a_click_in_the_gaps_between_tiles_clears_the_selection() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    let (x, y) = rt.find("f:file00.txt").expect("the first tile");
    for (gx, gy) in [
        (x + TILE_WIDTH / 2.0 + TILE_GAP / 2.0, y),
        (x, y + TILE_HEIGHT / 2.0 + TILE_GAP / 2.0),
    ] {
        rt.state.select_id("f:file05.txt");
        rt.frame(0.05);
        assert_eq!(
            rt.state.selection_len(),
            1,
            "the click starts from a selection"
        );

        rt.pointer_down(gx, gy);
        rt.frame(0.05);
        rt.pointer_up(gx, gy);
        rt.frame(0.1);
        assert_eq!(
            rt.state.listing.focused(),
            None,
            "nothing is picked at {gx},{gy}"
        );
        assert_eq!(
            rt.state.selection_len(),
            0,
            "a click between tiles clears the selection"
        );
    }
}

#[test]
fn the_gaps_between_tiles_start_a_box_rather_than_a_drag() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let (x, y) = rt.find("f:file00.txt").expect("the first tile");
    for (gx, gy) in [
        (x + TILE_WIDTH / 2.0 + TILE_GAP / 2.0, y),
        (x, y + TILE_HEIGHT / 2.0 + TILE_GAP / 2.0),
    ] {
        rt.pointer_down(gx, gy);
        rt.frame(0.05);
        rt.pointer_move(gx + 30.0, gy + 12.0);
        rt.frame(0.05);
        assert!(
            rt.state.marquee.is_some(),
            "a press at {gx},{gy} starts a selection box"
        );
        assert!(
            rt.state.file_drag.is_none(),
            "no tile is picked up at {gx},{gy}"
        );
        assert!(rt.find("drag-badge").is_none(), "nothing is dragged");
        rt.pointer_up(gx + 30.0, gy + 12.0);
        rt.frame(0.1);
    }
}

#[test]
fn a_box_sweeps_only_the_tiles_it_covers() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    let (x, y) = rt.find("f:file00.txt").expect("the first tile");
    let edge = x + TILE_WIDTH / 2.0;
    rt.pointer_down(edge + 2.0, y);
    rt.frame(0.05);
    rt.pointer_move(edge + 5.0, y + 6.0);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selection_len(),
        0,
        "a box drawn only in the gap takes nothing"
    );
    rt.pointer_up(edge + 5.0, y + 6.0);
    rt.frame(0.1);

    rt.pointer_down(edge + 2.0, y);
    rt.frame(0.05);
    rt.pointer_move(edge + TILE_GAP + 6.0, y + 6.0);
    rt.frame(0.05);
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file01.txt"],
        "only the tile the box covers"
    );
    rt.pointer_up(edge + TILE_GAP + 6.0, y + 6.0);
    rt.frame(0.1);
}

#[test]
fn the_grid_toolbar_sorts_from_the_tiles() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.frame(0.1);
    let list_top = rt.state.rows_view[1];

    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    assert!(
        rt.find("grid-sort-name").is_some(),
        "the grid offers the sort controls its header used to"
    );
    assert_eq!(
        rt.state.rows_view[1], list_top,
        "the viewport starts under the sort toolbar, as the list's does"
    );
    let (toolbar, _) = rt
        .presented("grid-toolbar")
        .expect("the sort toolbar is drawn");
    let (tile, _) = rt.presented("f:alpha").expect("the first tile is drawn");
    assert!(
        (tile[1] - (toolbar[1] + toolbar[3]) - GRID_TOP_MARGIN).abs() < 0.5,
        "the tiles sit a margin under the sort toolbar: {} below it",
        tile[1] - (toolbar[1] + toolbar[3])
    );

    click(&mut rt, "grid-sort-size");
    assert_eq!(
        names(&rt.state),
        ["alpha", "file2.txt", "file10.txt", "notes.md"]
    );
    assert_eq!(rt.state.sort_column(), ("size", SortDir::Ascending));

    click(&mut rt, "grid-sort-size");
    assert_eq!(
        names(&rt.state),
        ["alpha", "notes.md", "file10.txt", "file2.txt"],
        "a second click reverses the sort"
    );
    assert_eq!(rt.state.sort_column(), ("size", SortDir::Descending));

    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    assert!(
        rt.find("size").is_some(),
        "the table's header shows the same sort"
    );
    assert_eq!(rt.state.sort_column(), ("size", SortDir::Descending));
}

#[test]
fn the_sort_chevron_turns_over_when_the_direction_reverses() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let turn = |rt: &rune::Runtime<App>| {
        rt.presented_pose("grid-sort-size/sort")
            .expect("the sorted column shows a chevron")
            .rotation()
    };
    let settle = |rt: &mut rune::Runtime<App>| {
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
    };

    click(&mut rt, "grid-sort-size");
    settle(&mut rt);
    assert!(
        (turn(&rt) - std::f32::consts::PI).abs() < 0.01,
        "an ascending sort points up: {}",
        turn(&rt)
    );

    let (x, y) = rt.find("grid-sort-size").expect("the sort control");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    let turning = turn(&rt);
    assert!(
        turning > 0.01 && turning < std::f32::consts::PI - 0.01,
        "the chevron turns rather than swapping glyphs: {turning}"
    );

    settle(&mut rt);
    assert!(
        turn(&rt).abs() < 0.01,
        "a descending sort points down: {}",
        turn(&rt)
    );
}

#[test]
fn the_band_under_the_sort_bar_is_empty_space_and_the_card_starts_at_its_edge() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let (toolbar, _) = rt.presented("grid-toolbar").expect("the sort toolbar");
    let band = toolbar[1] + toolbar[3] + GRID_TOP_MARGIN * 0.5;
    let x = rt.state.rows_view[0] + 40.0;
    rt.state.select_id("f:notes.md");
    rt.frame(0.05);
    rt.pointer_down(x, band);
    rt.frame(0.05);
    rt.pointer_move(x + 40.0, band);
    rt.frame(0.05);
    assert!(
        rt.state.marquee.is_some(),
        "the margin under the sort bar starts a box"
    );
    assert!(rt.state.file_drag.is_none(), "it picks no tile up");
    assert_eq!(rt.state.selection_len(), 0, "and clears the selection");
    rt.pointer_up(x + 40.0, band);
    rt.frame(0.1);

    let (tile, _) = rt.presented("f:alpha").expect("the first tile");
    let (tx, ty, _, th) = (tile[0], tile[1], tile[2], tile[3]);
    rt.pointer_down(tx + 2.0, ty + th * 0.5);
    rt.frame(0.05);
    rt.pointer_move(tx + 80.0, ty + th * 0.5 + 20.0);
    rt.frame(0.05);
    assert!(
        rt.state
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging),
        "the tile's own edge picks it up"
    );
    rt.pointer_up(tx + 80.0, ty + th * 0.5 + 20.0);
    rt.frame(0.1);
}

#[test]
fn a_grid_marquee_over_the_sort_toolbar_scrolls_the_tiles() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let (x, y) = rt.find("files-table").expect("the grid viewport");
    for _ in 0..3 {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        scroll_offset(&rt) > 100.0,
        "the grid scrolled down first: {}",
        scroll_offset(&rt)
    );

    let [gx, gy, _, _] = rt.presented("files-table").expect("the viewport").0;
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt.pointer_down(gx + 40.0, gy + 50.0);
    rt.frame(0.05);
    rt.pointer_move(gx + 100.0, gy + 80.0);
    rt.frame(0.05);
    assert!(
        rt.state.marquee.is_some(),
        "Option starts a box over the tiles"
    );

    let [_, ty, _, th] = rt.presented("grid-toolbar").expect("the toolbar").0;
    rt.pointer_move(gx + 40.0, ty + th * 0.5);
    rt.frame(0.05);
    let before = scroll_offset(&rt);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        scroll_offset(&rt) < before - 10.0,
        "the box's edge over the toolbar scrolled the tiles up: {before} -> {}",
        scroll_offset(&rt)
    );

    rt.pointer_up(gx + 40.0, ty + th * 0.5);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.1);
}

#[test]
fn the_grid_choice_is_remembered_for_the_folder() {
    let dir = fixture();
    let (app, _path) = app_in_config_dir(&dir);
    let mut rt = runtime(app);
    rt.frame(0.0);

    click(&mut rt, "toggle-layout");
    assert!(rt.state.is_grid());
    let views = fs::read_to_string(dir.path().join("views.kdl")).unwrap();
    assert!(views.contains("layout grid"), "{views}");

    let remembered = crate::views::Views::at(dir.path().join("views.kdl")).get(dir.path());
    assert_eq!(remembered.layout, Some(crate::app::Layout::Grid));
}

#[test]
fn grid_arrows_walk_across_row_edges_and_keep_their_column() {
    let dir = long_folder(24);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let columns = rt.state.grid_columns();
    assert!(columns > 1, "the window fits several tiles across");
    let len = rt.state.listing.len();
    let key = |rt: &mut rune::Runtime<App>, key| {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    };
    let focused = |rt: &rune::Runtime<App>| {
        rt.state
            .listing
            .focused()
            .map(|id| {
                id.strip_prefix("f:file")
                    .unwrap()
                    .trim_end_matches(".txt")
                    .to_owned()
            })
            .expect("a tile is focused")
    };

    click(&mut rt, "f:file00.txt");
    key(&mut rt, Key::Home);
    for _ in 1..columns {
        key(&mut rt, Key::Right);
    }
    assert_eq!(
        focused(&rt),
        format!("{:02}", columns - 1),
        "the row's last tile"
    );
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt),
        format!("{:02}", columns),
        "Right at the row's end moves to the next row's first tile"
    );
    key(&mut rt, Key::Left);
    assert_eq!(
        focused(&rt),
        format!("{:02}", columns - 1),
        "Left at the row's start moves back to the previous row's last tile"
    );
    rt.key(KeyEvent {
        key: Key::Right,
        mods: shift(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(focused(&rt), format!("{:02}", columns));
    assert_eq!(
        rt.state.selected_ids(),
        [
            format!("f:file{:02}.txt", columns - 1),
            format!("f:file{:02}.txt", columns),
        ],
        "Shift+Right across a row edge extends the range to the next row's first tile"
    );
    key(&mut rt, Key::Left);

    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt),
        format!("{:02}", 2 * columns - 1),
        "Down keeps the column"
    );
    for _ in 1..columns {
        key(&mut rt, Key::Left);
    }
    assert_eq!(
        focused(&rt),
        format!("{:02}", columns),
        "the row's first tile"
    );
    key(&mut rt, Key::Left);
    assert_eq!(
        focused(&rt),
        format!("{:02}", columns - 1),
        "Left at the row's start wraps to the previous row's last tile"
    );

    key(&mut rt, Key::Home);
    key(&mut rt, Key::Left);
    assert_eq!(
        focused(&rt),
        "00",
        "Left at the listing's first tile stays put"
    );
    key(&mut rt, Key::End);
    key(&mut rt, Key::Right);
    assert_eq!(
        focused(&rt),
        format!("{:02}", len - 1),
        "Right at the listing's last tile stays put"
    );

    // The last row may be short: Down from the row above it, past its final tile's
    // column, settles on that final tile, and Up keeps the new column.
    let last = len - 1;
    let last_row_start = last - last % columns;
    let key_state = format!("f:file{:02}.txt", last_row_start - 1);
    click(&mut rt, &key_state);
    key(&mut rt, Key::Down);
    assert_eq!(
        focused(&rt),
        format!("{last:02}"),
        "Down into a short last row lands on its nearest tile"
    );
    key(&mut rt, Key::Up);
    assert_eq!(
        focused(&rt),
        format!("{:02}", last - columns),
        "Up keeps the column of the tile it came from"
    );

    click(&mut rt, &format!("f:file{last_row_start:02}.txt"));
    key(&mut rt, Key::Left);
    assert_eq!(
        focused(&rt),
        format!("{:02}", last_row_start - 1),
        "Left at the short last row's start returns to the previous row's last tile"
    );
}

#[test]
fn grid_page_keys_move_by_the_rows_on_screen() {
    let dir = long_folder(120);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    let columns = rt.state.grid_columns();
    let height = rt.state.rows_view[3];
    assert!(height > 0.0, "the viewport has been laid out");
    let page_rows = (height / GRID_ROW_HEIGHT).floor() as usize;
    assert!(page_rows >= 1, "at least one row fits");
    assert_ne!(
        page_rows, 10,
        "the fitted page is not the old fixed ten rows"
    );
    let key = |rt: &mut rune::Runtime<App>, key| {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    };

    click(&mut rt, "f:file00.txt");
    key(&mut rt, Key::Home);
    key(&mut rt, Key::PageDown);
    let expected = (page_rows * columns).min(rt.state.listing.len() - 1);
    assert_eq!(
        rt.state.listing.focused(),
        Some(format!("f:file{expected:02}.txt").as_str()),
        "PageDown moves the rows that fit, in the same column"
    );

    key(&mut rt, Key::PageUp);
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:file00.txt"),
        "PageUp returns by the same page"
    );
}

#[test]
fn renaming_a_tile_onto_an_off_screen_row_reveals_it_in_the_grid() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    assert!(rt.state.is_grid());
    assert!(
        rt.find("f:file00.txt").is_some(),
        "the first tile starts on screen"
    );

    rt.state.select_id("f:file00.txt");
    rt.state.begin_rename();
    rt.state
        .sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text("zzz-renamed.txt");
    rt.state.submit_sheet(&mut rune::Tx::default());
    // The read the rename asks for lands on a worker, in a later poll than the submit.
    for _ in 0..300 {
        if rt.state.listing.focused() == Some("f:zzz-renamed.txt") {
            break;
        }
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    assert!(dir.path().join("zzz-renamed.txt").exists());
    assert_eq!(rt.state.listing.focused(), Some("f:zzz-renamed.txt"));
    assert!(
        scroll_offset(&rt) > 0.0,
        "the reveal scrolled the grid: {}",
        scroll_offset(&rt)
    );
    assert!(
        rt.find("f:zzz-renamed.txt").is_some(),
        "the renamed tile sits past the last row, so the reveal scrolls its grid row in"
    );
}

#[test]
fn switching_to_the_grid_reveals_the_focused_tile() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:file50.txt");
    rt.frame(0.1);
    assert!(
        rt.find("f:file50.txt").is_none(),
        "the focused row starts below the fold"
    );

    click(&mut rt, "toggle-layout");
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }

    assert_eq!(rt.state.layout, Layout::Grid);
    assert_eq!(rt.state.listing.focused(), Some("f:file50.txt"));
    assert!(
        scroll_offset(&rt) > 0.0,
        "the switch scrolled the grid to the focused tile: {}",
        scroll_offset(&rt)
    );
    assert!(
        rt.find("f:file50.txt").is_some(),
        "the switch reveals the focused tile at its grid row, not the old list offset"
    );
}

#[test]
fn clicking_the_grid_takes_the_keyboard_from_the_terminal() {
    let dir = fixture();
    let mut app = app(&dir);
    app.term.open(dir.path().to_path_buf());
    assert!(app.term.focus, "the shell starts with the keyboard");
    let mut rt = runtime(app);
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);
    assert!(
        rt.state.term.focus,
        "switching layout leaves the shell its keys"
    );

    click(&mut rt, "f:notes.md");
    assert!(
        !rt.state.term.focus,
        "a press on a tile defocuses the terminal, as the list's viewport does"
    );
    assert_eq!(rt.state.listing.focused(), Some("f:notes.md"));

    rt.state.term.set_focus(true);
    let (x, y) = rt.find("f:notes.md").expect("the tile is on screen");
    let gx = x + TILE_WIDTH / 2.0 + TILE_GAP / 2.0;
    let gy = y + TILE_HEIGHT / 2.0;
    rt.pointer_down(gx, gy);
    rt.pointer_up(gx, gy);
    rt.frame(0.1);
    assert!(
        !rt.state.term.focus,
        "a press in the gaps between tiles defocuses the terminal too"
    );
}

#[test]
fn clicking_an_empty_folder_takes_the_keyboard_from_the_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(&dir);
    app.term.open(dir.path().to_path_buf());
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(rt.state.term.focus, "the shell starts with the keyboard");
    assert!(rt.find("empty").is_some(), "the empty state is on screen");

    click(&mut rt, "empty");
    assert!(
        !rt.state.term.focus,
        "a press on the empty folder defocuses the terminal, in either layout"
    );
}

#[test]
fn a_focused_grid_sort_button_sorts_on_return() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "toggle-layout");
    rt.frame(0.1);

    click(&mut rt, "grid-sort-size");
    assert_eq!(rt.state.sort_column(), ("size", SortDir::Ascending));
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.sort_column(),
        ("size", SortDir::Descending),
        "Return presses the focused sort button as a click does"
    );
}
