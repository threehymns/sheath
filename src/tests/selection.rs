use super::helpers::*;
use crate::keybinds::Action;
use rune::{Key, KeyEvent, Mods};

#[test]
fn clicking_selects_a_row_and_double_clicking_enters_the_folder() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x, y) = rt.find("f:alpha").expect("the alpha row is on screen");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:alpha"));
    assert_eq!(rt.state.cwd, dir.path());

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, dir.path().join("alpha"));
}

#[test]
fn invert_selection_swaps_which_rows_are_selected() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    let total = app.listing.len();

    app.invert_selection();
    assert_eq!(app.selection_len(), total - 1);
    assert!(!app.is_selected("f:notes.md"));
    assert!(app.is_selected("f:alpha"));
    assert!(
        app.listing.focused().is_some(),
        "the inspector still has a row"
    );

    app.deselect_all();
    assert_eq!(app.selection_len(), 0);
    assert!(app.listing.focused().is_none());
}

#[test]
fn the_file_area_tab_stops_are_its_viewport_and_its_sort_controls() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    // The rows and tiles themselves never take focus — the viewport walks them — but
    // the sort controls are Tab stops in either layout, so the columns can be sorted
    // from the keyboard.
    for (layout, expected) in [
        (
            "list",
            vec![
                "files-table",
                "kind",
                "modified",
                "name",
                "resize",
                "resize",
                "resize",
                "size",
            ],
        ),
        (
            "grid",
            vec![
                "files-table",
                "grid-sort-kind",
                "grid-sort-modified",
                "grid-sort-name",
                "grid-sort-size",
            ],
        ),
    ] {
        if layout == "grid" {
            click(&mut rt, "toggle-layout");
            rt.frame(0.2);
        }
        let mut focusable: Vec<String> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                e.focusable && (e.path.contains("/file-table") || e.path.contains("/file-grid"))
            })
            .map(|e| e.key.unwrap_or_else(|| e.path.clone()))
            .collect();
        focusable.sort();
        assert_eq!(
            focusable, expected,
            "{layout}: the file area's focus targets"
        );
    }
}

#[test]
fn page_down_moves_by_the_rows_on_screen_in_the_list() {
    let dir = long_folder(60);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file00.txt");
    rt.key(KeyEvent {
        key: Key::Home,
        mods: Mods::default(),
    });
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    let height = rt.state.rows_view[3];
    assert!(height > 0.0, "the viewport has been laid out");
    let fitted = (height / crate::app::ROW_HEIGHT).floor() as usize;
    assert!(fitted >= 1, "at least one row fits");
    assert_ne!(fitted, 10, "the fitted page is not the old fixed ten rows");
    rt.key(KeyEvent {
        key: Key::PageDown,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.listing.focused(),
        Some(format!("f:file{fitted:02}.txt").as_str()),
        "PageDown moves the rows that fit"
    );

    rt.key(KeyEvent {
        key: Key::PageUp,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:file00.txt"),
        "PageUp returns by the same page"
    );
}

#[test]
fn arrow_keys_walk_the_rows_when_nothing_has_focus() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:alpha"));

    rt.state.navigate(dir.path().join("alpha"));
    rt.frame(0.1);
    rt.key(KeyEvent {
        key: Key::Backspace,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.cwd, dir.path());
}

#[test]
fn shift_clicking_extends_the_selection_from_the_last_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    assert_eq!(rt.state.selected_ids(), ["f:file2.txt"]);

    click_with(&mut rt, "f:notes.md", shift());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "Shift-click selects the range between the anchor and the click"
    );
    assert_eq!(rt.state.phrase_for_count(), "3 of 4 selected · 31 B");
}

#[test]
fn command_clicking_toggles_a_row_in_and_out_of_the_selection() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", command());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:notes.md"],
        "Cmd-click adds a row"
    );

    click_with(&mut rt, "f:notes.md", command());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt"],
        "Cmd-click again takes it back out"
    );
    assert_eq!(
        rt.state.listing.focused().as_deref(),
        Some("f:file2.txt"),
        "the inspector follows a row that is still selected"
    );
}

#[test]
fn escape_takes_a_selection_back_to_one_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    assert_eq!(rt.state.selection_len(), 3);

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.selection_len(), 1, "Escape narrows the selection");
    assert!(rt.state.listing.focused().is_some());
}

#[test]
fn ctrl_shift_clicking_keeps_the_selection_and_adds_a_range() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:file10.txt", shift());
    assert_eq!(rt.state.selected_ids(), ["f:file2.txt", "f:file10.txt"]);

    click_with(&mut rt, "f:notes.md", control_shift());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "Ctrl+Shift+click adds the range and keeps what was selected"
    );
}

#[test]
fn ctrl_shift_clicking_after_a_far_click_keeps_both_groups() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:notes.md");
    click_with(&mut rt, "f:alpha", control_shift());
    assert_eq!(
        rt.state.selected_ids(),
        ["f:alpha", "f:file2.txt", "f:file10.txt", "f:notes.md"],
        "the range from the anchor joins the row that was already selected"
    );
}

#[test]
fn command_a_selects_every_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    let select_all = event_for(&rt.state, Action::SelectAll, Key::Command('a'));
    rt.key(select_all);
    rt.frame(0.1);
    assert_eq!(rt.state.selection_len(), 4);
    assert_eq!(
        rt.state.phrase_for_count(),
        "4 of 4 selected",
        "a folder among them makes the files' bytes a partial total, so no size suffix"
    );
}

#[test]
fn shift_arrow_extends_the_selection() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    for _ in 0..2 {
        rt.key(KeyEvent {
            key: Key::Down,
            mods: shift(),
        });
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file2.txt", "f:file10.txt", "f:notes.md"],
        "Shift+Down grows the range from the anchor"
    );

    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.selection_len(),
        1,
        "a plain arrow collapses back to one row"
    );
}

#[test]
fn revealing_inside_an_archive_names_the_archive_file() {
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
    let mut archived = app(&dir);
    archived.open_archive(archive.clone());
    archived.select_id("f:readme.txt");
    let inner_path = archived
        .selected_entry()
        .expect("the archived row is chosen")
        .path
        .clone();

    assert!(archived.in_archive());
    assert_eq!(
        archived.reveal_target(&inner_path),
        archive,
        "Reveal would show the archive file itself, not the path through it that \
         names nothing on disk"
    );

    let plain = app(&dir);
    let file = dir.path().join("notes.md");
    assert_eq!(
        plain.reveal_target(&file),
        file,
        "outside an archive Reveal still names the row itself"
    );
}

#[test]
fn a_click_inside_a_selection_narrows_it_to_the_clicked_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    assert_eq!(rt.state.selection_len(), 3);

    click(&mut rt, "f:file10.txt");
    assert_eq!(
        rt.state.selected_ids(),
        ["f:file10.txt"],
        "a click without a drag narrows a selection to its row"
    );
}
