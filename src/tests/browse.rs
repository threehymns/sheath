use super::helpers::*;
use crate::app::Preview;
use rune::{Key, KeyEvent, Mods, PointerButton};
use rune_kit::SortDir;
use std::fs;

#[test]
fn folders_sort_first_and_names_sort_naturally() {
    let dir = fixture();
    let app = app(&dir);
    assert_eq!(
        names(&app),
        ["alpha", "file2.txt", "file10.txt", "notes.md"]
    );
}

#[test]
fn hidden_entries_stay_out_until_asked_for() {
    let dir = fixture();
    let mut app = app(&dir);
    assert!(!names(&app).contains(&".secret"));
    app.toggle_hidden();
    assert!(names(&app).contains(&".secret"));
    assert_eq!(app.phrase_for_count(), "5 items");
}

#[test]
fn a_selection_with_a_folder_carries_no_file_only_size_suffix() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_all();
    assert_eq!(
        app.phrase_for_count(),
        "4 of 4 selected",
        "a folder among them makes the files' bytes a partial total, as in the inspector"
    );
    app.clear_selection();
    app.select_id("f:file2.txt");
    app.listing.toggle("f:notes.md");
    assert!(
        app.phrase_for_count().starts_with("2 of 4 selected · "),
        "files alone still carry their size: {}",
        app.phrase_for_count()
    );
}

#[test]
fn searching_filters_the_visible_rows() {
    let dir = fixture();
    let mut app = app(&dir);
    app.search = rune::TextEdit::new("file");
    app.apply_filter();
    app.settle_find();
    let mut found = names(&app);
    found.sort();
    assert_eq!(found, ["file10.txt", "file2.txt"]);
    assert_eq!(app.phrase_for_count(), "2 of 4 items");
}

#[test]
fn the_search_field_shows_clear_only_with_text() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let empty = rt.elements();
    assert!(
        empty
            .iter()
            .any(|e| e.key.as_deref() == Some("search-shortcut")),
        "an empty field shows the chord that focuses it"
    );
    assert!(
        !empty.iter().any(|e| e.path.contains("/search/action")),
        "an empty field draws no clear button"
    );

    rt.state.search = rune::TextEdit::new("file");
    rt.state.apply_filter();
    rt.state.settle_find();
    rt.invalidate();
    rt.frame(0.1);

    let typed: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    assert!(
        !typed
            .iter()
            .any(|e| e.key.as_deref() == Some("search-shortcut")),
        "a field with text hides the chord"
    );
    assert!(
        typed.iter().any(|e| e.path.contains("/search/action")),
        "a field with text can be cleared"
    );
}

#[test]
fn sorting_by_size_keeps_folders_on_top() {
    let dir = fixture();
    let mut app = app(&dir);
    app.sort = ("size".to_owned(), SortDir::Descending);
    app.sort_entries();
    app.apply_filter();
    assert_eq!(
        names(&app),
        ["alpha", "notes.md", "file10.txt", "file2.txt"]
    );
}

#[test]
fn navigation_has_a_history() {
    let dir = fixture();
    let mut app = app(&dir);
    let start = app.cwd.clone();
    let alpha = dir.path().join("alpha");

    app.navigate(alpha.clone());
    assert_eq!(app.cwd, alpha);
    assert!(app.can_back());
    assert!(!app.can_forward());

    app.back();
    assert_eq!(app.cwd, start);
    assert!(app.can_forward());

    app.forward();
    assert_eq!(app.cwd, alpha);
}

#[test]
fn the_mouse_side_buttons_walk_the_history() {
    let dir = fixture();
    let mut app = app(&dir);
    let start = app.cwd.clone();
    let alpha = dir.path().join("alpha");
    fs::write(alpha.join("inside.txt"), "x").unwrap();
    app.navigate(alpha.clone());

    let mut rt = runtime(app);
    rt.frame(0.1);
    let (x, y) = rt.find("files-table").expect("the list is on screen");

    rt.button_down(x, y, PointerButton::Back);
    rt.button_up(x, y, PointerButton::Back);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, start, "Back returns to the folder before");

    rt.button_down(x, y, PointerButton::Forward);
    rt.button_up(x, y, PointerButton::Forward);
    rt.frame(0.1);
    assert_eq!(rt.state.cwd, alpha, "Forward returns to the folder after");
}

#[test]
fn selecting_a_text_file_fills_the_preview() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    assert_eq!(app.selected().as_deref(), Some("f:notes.md"));
    assert!(
        matches!(app.preview, Some(Preview::Reading)),
        "the file is read on a worker, not on the frame that selected it"
    );
    app.settle_read();
    let Some(Preview::Text(body)) = &app.preview else {
        panic!("expected a text preview")
    };
    assert!(body.contains("Hello preview."));

    app.select_id("f:alpha");
    assert!(
        matches!(app.preview, Some(Preview::Folder(None))),
        "the count is read on a worker, not on the frame that selected the folder"
    );
    app.settle_read();
    assert!(matches!(app.preview, Some(Preview::Folder(Some(0)))));
}

#[test]
fn a_read_for_a_row_the_window_left_does_not_replace_the_preview() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:alpha");
    assert!(
        matches!(app.preview, Some(Preview::Folder(None))),
        "the folder's count is still coming"
    );
    // Moving to a file cancels the folder's read; the old answer must not land on the new row.
    app.select_id("f:notes.md");
    app.settle_read();
    assert!(
        matches!(app.preview, Some(Preview::Text(_))),
        "the file's preview is the one on screen"
    );
}

#[test]
fn leaving_a_selection_cancels_its_read() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:alpha");
    app.clear_selection();
    assert!(app.preview.is_none());
    app.settle_read();
    assert!(
        app.preview.is_none(),
        "nothing lands for a row the window left"
    );
}

#[test]
fn a_reload_keeps_the_preview_it_already_showed() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.settle_read();
    assert!(matches!(app.preview, Some(Preview::Text(_))));

    // The refresh reads the file again; the answer on screen stays until the new one lands.
    app.reload();
    app.settle_scan();
    assert!(
        matches!(app.preview, Some(Preview::Text(_))),
        "a reload does not replace a finished preview with a placeholder"
    );
}

#[test]
fn a_reload_answers_for_the_row_focused_when_it_lands() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.settle_read();

    // The read is asked for while `notes.md` is focused, and the window moves to another file
    // before it lands.
    app.reload();
    app.select_id("f:file2.txt");
    app.settle_read();
    fs::write(
        dir.path().join("file2.txt"),
        "changed while the read was out",
    )
    .unwrap();
    app.settle_scan();
    app.settle_read();

    let Some(Preview::Text(body)) = &app.preview else {
        panic!("the focused file has its text on screen")
    };
    assert!(
        body.contains("changed while the read was out"),
        "the row the window is on when the read lands is the one read again: {body:?}"
    );
}

#[test]
fn refreshing_keeps_a_selection_of_several_rows() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    rt.state.reload();
    rt.invalidate();
    rt.frame(0.1);
    assert_eq!(rt.state.selection_len(), 3, "a refresh keeps the selection");
}

#[test]
fn a_reload_reads_the_folder_off_the_main_thread() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::write(dir.path().join("late.txt"), "late").unwrap();

    app.reload();
    // The pool can answer before the next line runs, so what says the read was off the main
    // thread is that its rows can only land in a poll, not that the request is still pending.
    assert!(
        !names(&app).contains(&"late.txt"),
        "reload returns before the read's rows land"
    );

    app.settle_scan();
    assert!(names(&app).contains(&"late.txt"), "the read lands its rows");
}

#[test]
fn a_folder_switch_reads_off_the_main_thread() {
    // Any folder can sit on a drive that has gone to sleep or on a network share, so the frame
    // that opens one never reads it: the read runs on the pool and lands in a later poll.
    let dir = fixture();
    let mut app = app(&dir);
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("one.txt"), "1").unwrap();

    app.navigate(sub);
    assert!(
        names(&app).is_empty(),
        "the frame that opened it read nothing"
    );

    app.settle_scan();
    assert_eq!(names(&app), ["one.txt"], "the read lands its rows");
    assert_eq!(app.phrase_for_count(), "1 item");
}

#[test]
fn a_sort_changed_while_the_read_runs_applies_when_it_lands() {
    let dir = long_folder(30);
    let mut app = app(&dir);
    app.reload();
    app.sort_by("name");
    app.settle_scan();
    let names = names(&app);
    assert_eq!(names.first().copied(), Some("file29.txt"));
    assert_eq!(names.last().copied(), Some("file00.txt"));
}

#[test]
fn a_header_click_sorts_and_clicking_again_reverses_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "size");
    assert_eq!(
        names(&rt.state),
        ["alpha", "file2.txt", "file10.txt", "notes.md"]
    );
    click(&mut rt, "size");
    assert_eq!(
        names(&rt.state),
        ["alpha", "notes.md", "file10.txt", "file2.txt"]
    );
    assert_eq!(
        rt.state.sort_column(),
        ("size", SortDir::Descending),
        "the header shows the sort it set"
    );
}

#[test]
fn column_widths_clamp_to_a_usable_range() {
    let mut app = app(&fixture());
    assert_eq!(app.size_width, 92.0);
    app.resize_column("size", 10.0);
    assert_eq!(app.size_width, 64.0, "too narrow is clamped");
    app.resize_column("size", 900.0);
    assert_eq!(app.size_width, 320.0, "too wide is clamped");
    app.reset_column("size");
    assert_eq!(app.size_width, 92.0);
    app.resize_column("modified", 240.0);
    assert_eq!(app.date_width, 240.0);
    app.resize_column("size", 101.0);
    assert_eq!(
        app.size_width, 100.0,
        "a sub-pixel wobble snaps to the 4pt grid"
    );
}

#[test]
fn dragging_a_header_edge_resizes_its_column() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    let (x, y) = rt
        .find("size/resize")
        .expect("the resize handle is on screen");
    rt.pointer_down(x, y);
    rt.frame(0.05);
    rt.pointer_move(x + 40.0, y);
    rt.frame(0.05);
    rt.pointer_up(x + 40.0, y);
    rt.frame(0.1);
    assert!(
        rt.state.size_width > 100.0,
        "the size column grew: {}",
        rt.state.size_width
    );
}

#[test]
fn typing_a_name_jumps_to_the_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:notes.md"));

    rt.key(KeyEvent {
        key: Key::Text("o".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:notes.md"));

    rt.state.clear_typeahead();
    for expected in ["f:file2.txt", "f:file10.txt"] {
        rt.key(KeyEvent {
            key: Key::Text("f".into()),
            mods: Mods::default(),
        });
        rt.frame(0.1);
        assert_eq!(rt.state.listing.focused().as_deref(), Some(expected));
    }
}

#[test]
fn typing_a_name_still_jumps_to_the_row_after_a_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:alpha"));
    rt.state.clear_typeahead();

    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.listing.focused().as_deref(),
        Some("f:notes.md"),
        "the clicked list still takes letters as names to jump to"
    );
}

#[test]
fn the_search_shortcut_works_after_a_click() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:alpha");
    rt.key(KeyEvent {
        key: Key::Text("/".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.search.focused, "the chord still focuses the field");

    rt.key(KeyEvent {
        key: Key::Text("notes".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    rt.state.settle_find();
    assert_eq!(rt.state.search.text, "notes", "the letters are the field's");
    assert_eq!(names(&rt.state), ["notes.md"], "the field filters the list");

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(
        rt.state.search.text.is_empty(),
        "Escape clears the field it focused"
    );
    assert_eq!(rt.state.listing.len(), 4, "the folder's rows are back");
}

#[test]
fn clicking_a_row_takes_the_keyboard_from_the_search_field() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "search");
    assert!(rt.state.search.focused);
    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(rt.state.search.text, "n");

    rt.state.search.clear();
    rt.state.apply_filter();
    rt.invalidate();
    rt.frame(0.1);
    click(&mut rt, "f:alpha");
    assert!(
        !rt.state.search.focused,
        "the list takes the keyboard when it is clicked"
    );

    rt.state.clear_typeahead();
    rt.key(KeyEvent {
        key: Key::Text("n".into()),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.search.text, "",
        "the letter no longer reaches the field"
    );
    assert_eq!(rt.state.listing.focused().as_deref(), Some("f:notes.md"));
}

#[test]
fn sorting_by_kind_groups_the_same_kinds_together() {
    let dir = fixture();
    let mut app = app(&dir);

    app.sort_by("kind");
    let kinds: Vec<&str> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.kind())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "Folder",
            "Markdown document",
            "Text document",
            "Text document"
        ],
        "folders lead, then the kinds read alphabetically"
    );

    app.sort_by("kind");
    let kinds: Vec<&str> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.kind())
        .collect();
    assert_eq!(
        kinds.first(),
        Some(&"Folder"),
        "folders stay first when the direction flips"
    );
    assert_eq!(
        kinds.last(),
        Some(&"Markdown document"),
        "and the rest read backwards"
    );
}

#[test]
fn opening_a_folder_remembers_it_for_the_next_launch() {
    let dir = fixture();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("session.kdl");
    let mut app = app(&dir);
    app.session = crate::session::Session::at(file.clone());

    app.navigate(dir.path().join("alpha"));
    // The navigation owes the write; the flush a close makes lands it.
    app.flush_session();

    let remembered = crate::session::Session::at(file);
    assert_eq!(
        remembered.folder(),
        Some(dir.path().join("alpha").as_path()),
        "the folder on screen is the one the next launch opens"
    );
}

#[test]
fn a_search_reaches_the_folders_below_the_one_on_screen() {
    let dir = fixture();
    fs::create_dir_all(dir.path().join("alpha").join("deep")).unwrap();
    fs::write(
        dir.path()
            .join("alpha")
            .join("deep")
            .join("notes-elsewhere.md"),
        "x",
    )
    .unwrap();
    let mut app = app(&dir);

    app.search.text = "notes".into();
    app.apply_filter();
    app.settle_find();
    let rows: Vec<(&str, Option<&str>)> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| (entry.name.as_str(), entry.relative.as_deref()))
        .collect();
    assert_eq!(rows.len(), 2, "both matches are listed: {rows:?}");
    assert!(
        rows.contains(&("notes.md", None)),
        "the folder's own match: {rows:?}"
    );
    assert!(
        rows.contains(&("notes-elsewhere.md", Some("alpha/deep"))),
        "the match below is listed with the folder it is in: {rows:?}"
    );

    app.search.clear();
    app.apply_filter();
    assert!(
        names(&app).contains(&"file2.txt"),
        "clearing the search puts the folder's own rows back: {:?}",
        names(&app)
    );
    assert!(!names(&app).contains(&"notes-elsewhere.md"));
}

#[test]
fn a_read_that_lands_during_a_search_keeps_the_folder_rows_for_the_clear() {
    let dir = fixture();
    let mut app = app(&dir);
    // The row arrives after the folder was listed, so only the read that lands during the search
    // can put it in the parked rows.
    fs::write(dir.path().join("late.txt"), "late").unwrap();

    // The read starts before the search parks the rows, and lands while the matches are shown.
    app.reload();
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();
    assert!(
        !names(&app).contains(&"late.txt"),
        "the search shows its matches, not the folder's rows"
    );

    app.search.clear();
    app.apply_filter();
    assert!(
        names(&app).contains(&"late.txt"),
        "the folder's fresh rows come back, not the ones the search parked: {:?}",
        names(&app)
    );
}

#[test]
fn a_sort_chosen_while_searching_stays_when_the_field_is_cleared() {
    let dir = fixture();
    let mut app = app(&dir);

    app.search = rune::TextEdit::new("file");
    app.apply_filter();
    app.settle_find();
    app.sort_by("size");
    app.sort_by("size");

    app.search.clear();
    app.apply_filter();
    assert_eq!(
        names(&app),
        ["alpha", "notes.md", "file10.txt", "file2.txt"],
        "the folder comes back in the size order the header shows"
    );

    // Folders no longer lead: the same parked rows sort by size alone.
    app.search = rune::TextEdit::new("file");
    app.apply_filter();
    app.settle_find();
    app.toggle_setting(crate::settings::Setting::FoldersFirst);
    app.search.clear();
    app.apply_filter();
    assert_eq!(
        names(&app),
        ["notes.md", "file10.txt", "file2.txt", "alpha"],
        "folders-first off reaches the parked rows too"
    );
}

#[test]
fn a_sort_changed_during_a_search_applies_to_the_folder_rows() {
    let dir = fixture();
    let mut app = app(&dir);

    // The read is asked for under the old sort, and lands while the matches are on screen.
    app.reload();
    app.search = rune::TextEdit::new("file");
    app.apply_filter();
    app.settle_find();
    app.sort_by("size");
    app.sort_by("size");
    app.settle_scan();

    app.search.clear();
    app.apply_filter();
    assert_eq!(
        names(&app),
        ["alpha", "notes.md", "file10.txt", "file2.txt"],
        "the parked rows took the sort the header shows"
    );
}

#[test]
fn an_empty_folder_offers_the_button_that_fills_it() {
    let empty = tempfile::tempdir().unwrap();
    let mut rt = runtime(app(&empty));
    rt.frame(0.0);

    assert!(
        rt.find("empty-new-folder").is_some(),
        "an empty folder offers New Folder"
    );
    click(&mut rt, "empty-new-folder");
    assert!(empty.path().join("New Folder").is_dir());
}

#[test]
fn a_name_in_two_subfolders_keeps_the_rows_apart() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("one")).unwrap();
    fs::create_dir_all(dir.path().join("two")).unwrap();
    fs::write(dir.path().join("one").join("dup.txt"), "one").unwrap();
    fs::write(dir.path().join("two").join("dup.txt"), "two").unwrap();
    let mut app = app(&dir);

    app.search = rune::TextEdit::new("dup");
    app.apply_filter();
    app.settle_find();
    assert_eq!(names(&app).len(), 2, "both matches are listed");
    let ids: Vec<&str> = (0..app.listing.len())
        .filter_map(|i| app.listing.row_id(i))
        .collect();
    assert_ne!(
        ids[0], ids[1],
        "the same name in two folders gets two ids: {ids:?}"
    );

    // The second match must resolve to itself, not to the first row of that name.
    let second = app.listing.row(1).expect("both matches are listed");
    let id = second.id.clone();
    let path = second.path.clone();
    app.select_id(&id);
    let selected = app.selected_entry().expect("the match is chosen");
    assert_eq!(
        selected.path, path,
        "the id names the row it was clicked on"
    );
}

#[test]
fn a_reload_during_a_search_refreshes_the_folder_rows_behind_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();

    // The file arrives after the folder was listed; only a read can put it in the parked rows.
    fs::write(dir.path().join("late.txt"), "late").unwrap();
    app.reload();
    app.settle_scan();
    app.settle_find();
    assert_eq!(names(&app), ["notes.md"], "the matches stay on screen");

    app.search.clear();
    app.apply_filter();
    assert!(
        names(&app).contains(&"late.txt"),
        "a refresh reads the folder even while a search owns the list: {:?}",
        names(&app)
    );
}

#[test]
fn a_read_that_lands_after_a_click_keeps_the_clicked_row() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.reload();

    // The read was asked for with file2.txt focused; the click moves on before it lands.
    app.select_id("f:notes.md");
    app.settle_scan();
    assert_eq!(
        app.selected().as_deref(),
        Some("f:notes.md"),
        "the read does not take the focus back to the row it started on"
    );
}

#[test]
fn a_reload_during_a_search_keeps_the_stale_matches_until_the_new_index_lands() {
    let dir = fixture();
    fs::create_dir_all(dir.path().join("alpha").join("deep")).unwrap();
    let mut app = app(&dir);
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    assert_eq!(names(&app), ["notes.md"]);

    // The match arrives after the index was built; only a rebuilt index can find it.
    fs::write(
        dir.path().join("alpha").join("deep").join("notes-new.md"),
        "x",
    )
    .unwrap();
    app.reload();
    app.settle_scan();
    assert_eq!(
        names(&app),
        ["notes.md"],
        "the stale matches stay on screen while the rebuild runs, not a blank list"
    );

    app.settle_find();
    let mut found = names(&app);
    found.sort();
    assert_eq!(found, ["notes-new.md", "notes.md"], "the new index lands");
}

#[test]
fn hidden_matches_below_show_when_hidden_rows_are_shown() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join(".notes-hidden.md"), "x").unwrap();
    let mut app = app(&dir);
    app.toggle_hidden();

    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    assert!(
        names(&app).contains(&".notes-hidden.md"),
        "a hidden match below is found when hidden rows are shown: {:?}",
        names(&app)
    );

    app.toggle_hidden();
    assert!(
        !names(&app).contains(&".notes-hidden.md"),
        "and hidden again they stay out, like a plain listing: {:?}",
        names(&app)
    );
}

#[test]
fn a_gitignored_match_below_shows_when_hidden_rows_are_off() {
    let dir = fixture();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".gitignore"), "ignored-notes.log\n").unwrap();
    fs::write(dir.path().join("alpha").join("ignored-notes.log"), "x").unwrap();
    let mut app = app(&dir);
    assert!(!app.show_hidden, "hidden rows start off");

    app.search = rune::TextEdit::new("ignored-notes");
    app.apply_filter();
    app.settle_find();
    assert_eq!(
        names(&app),
        ["ignored-notes.log"],
        "an ignored match below surfaces with hidden rows off: {:?}",
        names(&app)
    );
    assert_eq!(
        app.listing
            .row(0)
            .and_then(|entry| entry.relative.as_deref()),
        Some("alpha"),
        "the match is listed with the folder it was found in"
    );
}

#[test]
fn a_hidden_match_below_stays_out_until_hidden_rows_are_shown() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join(".notes-hidden.md"), "x").unwrap();
    let mut app = app(&dir);
    assert!(!app.show_hidden, "hidden rows start off");

    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    assert!(
        names(&app).contains(&"notes.md"),
        "the visible match is found: {:?}",
        names(&app)
    );
    assert!(
        !names(&app).contains(&".notes-hidden.md"),
        "the supplement does not leak hidden rows past the listing's filter: {:?}",
        names(&app)
    );

    app.toggle_hidden();
    assert!(
        names(&app).contains(&".notes-hidden.md"),
        "with hidden rows shown the hidden match appears: {:?}",
        names(&app)
    );
}

#[test]
fn an_ignored_file_that_arrives_late_waits_for_the_reload_that_rebuilds_the_supplement() {
    let dir = fixture();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".gitignore"), "late-ignored.log\n").unwrap();
    let mut app = app(&dir);

    app.search = rune::TextEdit::new("late-ignored");
    app.apply_filter();
    app.settle_find();
    assert!(
        !names(&app).contains(&"late-ignored.log"),
        "nothing matches yet"
    );

    // The file arrives after the index and its supplement were built. Searching again matches
    // the cache beside them, so it does not surface on a keystroke alone.
    fs::write(dir.path().join("alpha").join("late-ignored.log"), "x").unwrap();
    app.apply_filter();
    assert!(
        !names(&app).contains(&"late-ignored.log"),
        "the cached supplement is matched, not re-walked: {:?}",
        names(&app)
    );

    // A reload keeps serving the stale supplement while the rebuild runs, like the stale
    // index, and the file surfaces only once the rebuild lands and re-enumerates.
    app.reload();
    app.settle_scan();
    assert!(
        !names(&app).contains(&"late-ignored.log"),
        "the stale matches stay while the rebuild runs: {:?}",
        names(&app)
    );
    app.settle_find();
    assert!(
        names(&app).contains(&"late-ignored.log"),
        "the rebuilt supplement finds it: {:?}",
        names(&app)
    );
}

#[test]
fn an_archive_search_skips_matches_under_hidden_folders_when_hidden_rows_are_off() {
    use std::io::Write as _;

    let dir = fixture();
    let archive = dir.path().join("bundle.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        for (inner, body) in [
            (".config/notes.txt", &b"hidden\n"[..]),
            ("visible/notes.txt", &b"seen\n"[..]),
            ("notes.txt", &b"root\n"[..]),
        ] {
            writer
                .start_file(inner, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(body).unwrap();
        }
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.open_archive(archive);
    assert!(!app.show_hidden, "hidden rows start off");

    let matching = |app: &crate::app::App| {
        (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .filter(|entry| entry.name == "notes.txt")
            .map(|entry| entry.relative.as_ref().map(|relative| relative.to_owned()))
            .collect::<Vec<_>>()
    };
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    let found = matching(&app);
    assert_eq!(
        found.len(),
        2,
        "the hidden-folder match stays out: {found:?}"
    );
    assert!(
        !found
            .iter()
            .any(|relative| relative.as_deref() == Some(".config")),
        "no match comes from under .config: {found:?}"
    );

    app.toggle_hidden();
    let found = matching(&app);
    assert!(
        found
            .iter()
            .any(|relative| relative.as_deref() == Some(".config")),
        "with hidden rows shown the match under .config appears: {found:?}"
    );
}

#[test]
fn a_disk_search_hit_under_a_hidden_folder_stays_out_until_hidden_rows_are_shown() {
    let dir = fixture();
    fs::create_dir(dir.path().join(".config")).unwrap();
    fs::write(dir.path().join(".config").join("notes.txt"), "hidden\n").unwrap();
    fs::create_dir(dir.path().join("visible")).unwrap();
    fs::write(dir.path().join("visible").join("notes.txt"), "seen\n").unwrap();
    let mut app = app(&dir);
    assert!(!app.show_hidden, "hidden rows start off");

    let matching = |app: &crate::app::App| {
        (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .filter(|entry| entry.name == "notes.txt")
            .map(|entry| entry.relative.as_ref().map(|relative| relative.to_owned()))
            .collect::<Vec<_>>()
    };
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    let found = matching(&app);
    assert!(
        found
            .iter()
            .any(|relative| relative.as_deref() == Some("visible")),
        "the visible match is found: {found:?}"
    );
    assert!(
        !found
            .iter()
            .any(|relative| relative.as_deref() == Some(".config")),
        "no match comes from under .config while hidden rows are off: {found:?}"
    );

    app.toggle_hidden();
    let found = matching(&app);
    assert!(
        found
            .iter()
            .any(|relative| relative.as_deref() == Some(".config")),
        "with hidden rows shown the match under .config appears: {found:?}"
    );
}

#[test]
fn navigation_clears_the_error_banner_of_the_folder_left_behind() {
    let dir = fixture();
    let mut app = app(&dir);
    app.error = Some("Couldn’t read somewhere: no".to_owned());

    app.navigate(dir.path().join("alpha"));
    // The banner is cleared by showing the new location, before its read lands.
    assert_eq!(
        app.error, None,
        "leaving a folder takes its error banner with it"
    );
    app.settle_scan();
    assert_eq!(app.error, None, "and the clean read keeps it gone");
}

#[test]
fn up_is_available_from_an_archive_root_even_at_the_filesystem_root() {
    use std::io::Write as _;

    let dir = fixture();
    let archive = dir.path().join("bundle.zip");
    {
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        writer
            .start_file("notes.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"root\n").unwrap();
        writer.finish().unwrap();
    }
    let mut app = app(&dir);
    app.cwd = std::path::PathBuf::from("/");
    assert!(!app.can_up(), "no Up above the filesystem root");

    app.open_archive(archive);
    app.cwd = std::path::PathBuf::from("/");
    assert!(
        app.can_up(),
        "Up leaves an archive at its root even when the folder around it is /"
    );
}
