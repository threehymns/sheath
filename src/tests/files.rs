use super::helpers::*;
use crate::keybinds::Action;
use rune::Tx;
use std::fs;

#[test]
fn new_folder_picks_a_free_name_and_selects_it() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();

    app.new_folder(&mut tx);
    app.settle_scan();
    assert!(dir.path().join("New Folder").is_dir());
    assert_eq!(app.listing.focused(), Some("f:New Folder"));

    app.new_folder(&mut tx);
    app.settle_scan();
    assert!(dir.path().join("New Folder 2").is_dir());
    assert_eq!(app.listing.focused(), Some("f:New Folder 2"));
    assert!(names(&app).contains(&"New Folder 2"));
}

#[test]
fn the_toolbar_button_creates_and_selects_a_folder() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let (x, y) = rt
        .find("new-folder")
        .expect("the New Folder button is in the toolbar");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(dir.path().join("New Folder").is_dir());
    assert_eq!(rt.state.listing.focused(), Some("f:New Folder"));
}

#[test]
fn the_inspector_builds_a_scrollable_preview() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.settle_read();
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(rt.find("preview-scroll").is_some());
    assert!(rt.find("files-table").is_some());
}

#[test]
fn the_inspector_swaps_details_without_moving_them() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    assert!(
        rt.presented("inspector")
            .is_some_and(|(_, opacity)| opacity == 1.0),
        "the pane starts on its empty state"
    );

    let (x, y) = rt.find("f:notes.md").expect("the row is on screen");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);

    let mut swapped = 0;
    for e in rt.elements() {
        if e.exiting || !e.path.contains("pane-body/inspector") {
            continue;
        }
        swapped += 1;
        assert_eq!(e.opacity, 1.0, "{} fades in", e.path);
        assert!(!e.moving, "{} glides", e.path);
    }
    assert!(swapped > 3, "the details are drawn: {swapped} elements");
}

#[test]
fn the_inspector_summarises_a_selection_of_several_rows() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());

    assert!(rt.find("selection-summary").is_some());
    assert!(
        rt.find("preview-scroll").is_none(),
        "no single file preview for several rows"
    );
    assert_eq!(rt.state.selection_size(), 3 + 4 + 24);
    assert_eq!(rt.state.selection_folders(), 0);
}

#[test]
fn a_selection_with_a_folder_shows_no_size_in_the_inspector() {
    let dir = fixture();
    let mut app = app(&dir);
    app.listing
        .set_selection(["f:alpha".to_owned(), "f:notes.md".to_owned()].into());
    let mut rt = runtime(app);
    rt.frame(0.0);

    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("inspector"))
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        texts.iter().any(|text| text == "—"),
        "a folder among the chosen rows leaves the Size row blank: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "24 B"),
        "the file's bytes alone are not shown as the selection's size: {texts:?}"
    );
}

#[test]
fn a_pane_width_change_is_remembered_once_the_frame_settles() {
    let dir = fixture();
    let mut app = app(&dir);

    app.frame_begins();
    assert_eq!(
        app.session.sidebar_width(),
        None,
        "panes nobody touched write nothing"
    );

    app.sidebar.set_width(260.0);
    app.frame_begins();
    assert_eq!(app.session.sidebar_width(), Some(260.0));
    assert_eq!(
        app.session.inspector_width(),
        Some(286.0),
        "the inspector's width as it stands rides along"
    );

    app.sidebar.set_open(false);
    app.frame_begins();
    assert_eq!(
        app.session.sidebar_open(),
        Some(false),
        "closing the sidebar is remembered with its width"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn copy_path_for_an_archive_entry_is_the_archive_itself() {
    let dir = fixture();
    let archive = super::archive::zip_with(&dir, "bundle.zip", &[("readme.txt", b"hello\n")]);
    let mut plain = app(&dir);
    plain.select_id("f:notes.md");

    let mut app = app(&dir);
    app.open_archive(archive.clone());
    app.select_id("f:readme.txt");
    let entry_path = app
        .selected_entry()
        .expect("the archive entry is selected")
        .path
        .clone();
    assert!(
        entry_path.starts_with(&archive),
        "the row's own path runs through the archive: {}",
        entry_path.display()
    );
    assert_eq!(
        app.copied_path(&entry_path),
        archive,
        "Copy Path carries the archive, the real path the entry lives at"
    );
    let mut rt = runtime(app);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|app, tx| app.copy_paths(tx));
    assert_eq!(
        clipboard.text().map(|t| t.to_string()),
        Some(crate::app::App::short_path(&archive)),
        "Copy Path copies the archive for an archive entry"
    );
    let entry_path = plain
        .selected_entry()
        .expect("the file is selected")
        .path
        .clone();
    assert_eq!(
        plain.copied_path(&entry_path),
        entry_path,
        "a row on disk copies its own path"
    );
}

#[test]
fn copy_and_paste_puts_a_copy_beside_the_file() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");

    app.run_action(Action::Copy, &mut tx);
    let mut rt = runtime(app);
    assert_eq!(
        fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "# Notes\n\nHello preview.\n",
        "copying leaves the file alone"
    );
    paste_via_key(&mut rt);

    assert_eq!(
        fs::read_to_string(dir.path().join("notes copy.md")).unwrap(),
        "# Notes\n\nHello preview.\n"
    );
    assert_eq!(
        rt.state.listing.focused(),
        Some("f:notes copy.md"),
        "the copy is selected"
    );

    paste_via_key(&mut rt);
    assert!(
        dir.path().join("notes copy 2.md").exists(),
        "a second paste numbers itself"
    );
}

#[test]
fn cut_and_paste_moves_the_file_into_the_folder_on_screen() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    app.run_action(Action::Cut, &mut tx);
    assert!(
        app.is_cut(&dir.path().join("file2.txt")),
        "cut rows are dimmed"
    );

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(dir.path().join("alpha").join("file2.txt").exists());
    assert!(!dir.path().join("file2.txt").exists());
    assert!(rt.state.clipboard.is_none(), "a cut is pasted once");
    assert_eq!(rt.state.listing.focused(), Some("f:file2.txt"));
}

#[test]
fn pasting_a_cut_whose_file_is_gone_says_so_and_keeps_the_cut() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    app.run_action(Action::Cut, &mut tx);
    let source = dir.path().join("file2.txt");
    assert!(app.is_cut(&source), "cut rows are dimmed");

    fs::remove_file(&source).unwrap();
    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("no longer exists")),
        "every source gone is reported: {:?}",
        rt.state.error
    );
    assert!(
        rt.state.clipboard.as_ref().is_some_and(|held| held.cut),
        "a paste that landed nothing does not spend the cut"
    );
    assert!(rt.state.is_cut(&source));
    assert!(!dir.path().join("alpha").join("file2.txt").exists());
}

#[test]
fn a_spent_cut_pastes_as_a_copy_not_a_second_move() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");
    action_key(&mut rt, Action::Cut, rune::Key::Command('x'));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    assert!(dir.path().join("alpha").join("notes.md").exists());
    assert!(!dir.path().join("notes.md").exists());
    assert!(rt.state.clipboard.is_none(), "a cut is pasted once");

    // A new file takes the cut's old name: the spent system offer, rewritten as a
    // copy, copies it instead of moving it away.
    fs::write(dir.path().join("notes.md"), "recreated").unwrap();
    rt.state.navigate(dir.path().to_path_buf());
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert_eq!(
        fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "recreated",
        "the second paste copied; it did not move the file again"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("notes copy.md")).unwrap(),
        "recreated"
    );
    assert!(dir.path().join("alpha").join("notes.md").exists());
}

#[test]
fn escape_collapsing_a_selection_drops_the_cut_but_escape_with_nothing_to_dismiss_keeps_it() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();
    app.run_action(Action::Cut, &mut tx);
    let source = dir.path().join("file2.txt");
    assert!(app.is_cut(&source));

    // Escape with a selection to collapse is handled, and drops the cut hold.
    let handled = crate::app::on_key(
        &mut app,
        &rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        },
        &mut tx,
    );
    assert!(handled);
    assert_eq!(app.selection_len(), 1, "Escape narrows the selection");
    assert!(
        !app.is_cut(&source),
        "the cut rows stop ghosting once Escape dismisses the selection"
    );

    // A cut made again on a single row, then Escape with nothing to dismiss:
    // not handled, and the cut is kept.
    app.select_id("f:file2.txt");
    app.run_action(Action::Cut, &mut tx);
    assert!(app.is_cut(&source));
    let handled = crate::app::on_key(
        &mut app,
        &rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        },
        &mut tx,
    );
    assert!(!handled);
    assert!(app.is_cut(&source), "an unhandled Escape keeps the cut");
}

#[test]
fn duplicate_copies_a_folder_and_everything_in_it() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("alpha").join("inner")).unwrap();
    fs::write(dir.path().join("alpha").join("inner").join("a.txt"), "a").unwrap();
    let mut tx = Tx::default();

    app.select_id("f:alpha");
    app.run_action(Action::Duplicate, &mut tx);

    assert!(dir.path().join("alpha copy").is_dir());
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha copy").join("inner").join("a.txt")).unwrap(),
        "a",
        "the folder's contents came with it"
    );
    assert!(dir.path().join("alpha").is_dir());
}

#[test]
fn copying_a_selection_copies_every_row() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();

    app.run_action(Action::Copy, &mut tx);
    let mut rt = runtime(app);
    paste_via_key(&mut rt);

    assert!(dir.path().join("file2 copy.txt").exists());
    assert!(dir.path().join("file10 copy.txt").exists());
    assert_eq!(rt.state.selection_len(), 2, "both copies are selected");
}

#[test]
fn pasting_with_nothing_copied_anywhere_does_nothing() {
    let dir = fixture();
    let app = app(&dir);
    let mut rt = runtime(app);
    // Paste is always offered — what the system clipboard holds cannot be known without
    // asking, and asking is the paste's first step — but with neither clipboard holding
    // files it lands nothing.
    assert!(rt.state.action_enabled(Action::Paste));
    paste_via_key(&mut rt);
    assert!(!dir.path().join("file2 copy.txt").exists());
    assert!(rt.state.error.is_none(), "no error: {:?}", rt.state.error);

    rt.state.select_id("f:file2.txt");
    rt.state.copy_selection(false, &mut Tx::default());
    paste_via_key(&mut rt);
    assert!(dir.path().join("file2 copy.txt").exists());
}

#[test]
fn a_copy_reaches_the_system_clipboard_and_pastes_from_it() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");
    action_key(&mut rt, Action::Copy, rune::Key::Command('c'));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    // The app's own hold forgotten: only what the copy wrote to the system clipboard remains.
    rt.state.clipboard = None;
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("notes.md")).unwrap(),
        "# Notes\n\nHello preview.\n",
        "the paste came from the system clipboard's file offer"
    );
    assert!(
        dir.path().join("notes.md").exists(),
        "a copy leaves the original"
    );
}

#[test]
fn a_cut_writes_the_marker_so_a_system_paste_moves() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:notes.md");
    action_key(&mut rt, Action::Cut, rune::Key::Command('x'));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    rt.state.clipboard = None;
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(dir.path().join("alpha").join("notes.md").exists());
    assert!(
        !dir.path().join("notes.md").exists(),
        "the cut marker made the system paste a move"
    );
}

#[test]
fn paste_drops_into_the_folder_that_is_selected() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:notes.md");
    app.run_action(Action::Copy, &mut tx);

    app.select_id("f:alpha");
    let mut rt = runtime(app);
    paste_via_key(&mut rt);

    assert!(
        dir.path().join("alpha").join("notes.md").exists(),
        "the copy lands inside the chosen folder under its own name, which is free there"
    );
    assert!(!dir.path().join("notes copy.md").exists());
    assert!(!dir.path().join("alpha").join("notes copy.md").exists());
}

#[test]
fn pasting_into_a_folder_where_the_name_is_taken_numbers_the_copy() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    fs::write(dir.path().join("alpha").join("notes.md"), "already here").unwrap();
    app.select_id("f:notes.md");
    app.run_action(Action::Copy, &mut tx);

    app.select_id("f:alpha");
    let mut rt = runtime(app);
    paste_via_key(&mut rt);

    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("notes.md")).unwrap(),
        "already here",
        "the file already there is left alone"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("notes copy.md")).unwrap(),
        "# Notes\n\nHello preview.\n",
        "the paste is numbered only because the name was taken"
    );
}

#[test]
fn pasting_a_folder_into_itself_is_refused() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();

    app.select_id("f:alpha");
    app.run_action(Action::Copy, &mut tx);
    // The copied folder is still the one selection, so the paste would land inside it.
    let mut rt = runtime(app);
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.is_some(),
        "the refusal is reported: {:?}",
        rt.state.error
    );
    assert!(
        !dir.path().join("alpha").join("alpha").exists()
            && !dir.path().join("alpha").join("alpha copy").exists(),
        "nothing was copied into the folder"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("inner.txt")).unwrap(),
        "inside"
    );
}

#[test]
fn a_cut_paste_whose_batch_collides_moves_nothing_and_keeps_the_cut() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::write(dir.path().join("free.txt"), "free").unwrap();
    fs::write(dir.path().join("clash.txt"), "the source").unwrap();
    fs::write(dir.path().join("alpha").join("clash.txt"), "already here").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![dir.path().join("free.txt"), dir.path().join("clash.txt")],
        true,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.as_deref().is_some_and(|error| {
            error.contains("clash.txt") && error.contains("already exists")
        }),
        "the collision is named: {:?}",
        rt.state.error
    );
    assert!(
        !dir.path().join("alpha").join("free.txt").exists(),
        "the item ahead of the collision did not move either"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("free.txt")).unwrap(),
        "free"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("clash.txt")).unwrap(),
        "the source"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("clash.txt")).unwrap(),
        "already here",
        "the file holding the name is left alone"
    );
    assert!(
        rt.state.clipboard.as_ref().is_some_and(|held| held.cut),
        "a refused cut paste keeps its hold"
    );
}

#[test]
fn a_cut_paste_of_two_sources_with_one_name_moves_nothing() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("beta")).unwrap();
    fs::write(dir.path().join("dup.txt"), "the root one").unwrap();
    fs::write(dir.path().join("alpha").join("dup.txt"), "alpha's").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            dir.path().join("dup.txt"),
            dir.path().join("alpha").join("dup.txt"),
        ],
        true,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("beta"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("dup.txt") && error.contains("both land")),
        "the doubled name is named: {:?}",
        rt.state.error
    );
    assert!(!dir.path().join("beta").join("dup.txt").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("dup.txt")).unwrap(),
        "the root one"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("dup.txt")).unwrap(),
        "alpha's"
    );
    assert!(
        rt.state.clipboard.as_ref().is_some_and(|held| held.cut),
        "a refused cut paste keeps its hold"
    );
}

#[test]
fn a_cut_paste_from_two_folders_reports_unique_collisions_in_order() {
    let dir = fixture();
    let mut app = app(&dir);
    let first = dir.path().join("first");
    let second = dir.path().join("second");
    let destination = dir.path().join("destination");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::write(first.join("clash.txt"), "first clash").unwrap();
    fs::write(first.join("dup.txt"), "first dup").unwrap();
    fs::write(second.join("dup.txt"), "second dup").unwrap();
    fs::write(second.join("clash.txt"), "second clash").unwrap();
    fs::write(destination.join("clash.txt"), "already here").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            first.join("clash.txt"),
            first.join("dup.txt"),
            second.join("dup.txt"),
            second.join("clash.txt"),
        ],
        true,
    ));
    let mut rt = runtime(app);
    rt.state.navigate(destination.clone());
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    let error = rt.state.error.as_deref().unwrap_or("");
    assert!(
        error.contains("An item named “clash.txt” already exists"),
        "the on-disk collision is named once: {error}"
    );
    assert!(
        error.contains("Two items named “dup.txt” can’t both land"),
        "the duplicate name is named once: {error}"
    );
    let existing_at = error
        .find("clash.txt")
        .expect("existing collision is named");
    let duplicate_at = error.find("dup.txt").expect("duplicate collision is named");
    assert!(
        existing_at < duplicate_at,
        "existing collisions are named before duplicates: {error}"
    );
    for (folder, name, text) in [
        (&first, "clash.txt", "first clash"),
        (&first, "dup.txt", "first dup"),
        (&second, "dup.txt", "second dup"),
        (&second, "clash.txt", "second clash"),
    ] {
        assert_eq!(
            fs::read_to_string(folder.join(name)).unwrap(),
            text,
            "{name} stays put"
        );
    }
    assert_eq!(
        fs::read_to_string(destination.join("clash.txt")).unwrap(),
        "already here"
    );
    assert!(!destination.join("dup.txt").exists());
    assert!(rt.state.clipboard.as_ref().is_some_and(|held| held.cut));
}

#[test]
fn a_cut_paste_with_a_spelled_around_parent_still_sees_the_same_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    let alpha = dir.path().join("alpha");
    fs::write(alpha.join("one.txt"), "one").unwrap();
    fs::write(alpha.join("two.txt"), "two").unwrap();
    let spelled = alpha.join("..").join("alpha");
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![spelled.join("one.txt"), spelled.join("two.txt")],
        true,
    ));
    let mut rt = runtime(app);
    rt.state.navigate(alpha.clone());
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    let error = rt.state.error.as_deref().unwrap_or("");
    assert!(
        error.contains("“one.txt”") && error.contains("“two.txt”"),
        "both files are named: {error}"
    );
    assert!(
        error.contains("already in this folder"),
        "the canonically equal parent is still refused: {error}"
    );
    assert_eq!(fs::read_to_string(alpha.join("one.txt")).unwrap(), "one");
    assert_eq!(fs::read_to_string(alpha.join("two.txt")).unwrap(), "two");
    assert!(rt.state.clipboard.as_ref().is_some_and(|held| held.cut));
}

#[test]
fn a_cut_paste_caches_each_source_parent_independently() {
    let dir = fixture();
    let mut app = app(&dir);
    let source = dir.path().join("source");
    let destination = dir.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::write(source.join("moved.txt"), "moved").unwrap();
    fs::write(destination.join("stays.txt"), "stays").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![source.join("moved.txt"), destination.join("stays.txt")],
        true,
    ));
    let mut rt = runtime(app);
    rt.state.navigate(destination.clone());
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    assert!(
        rt.state.error.is_none(),
        "the other parent lands: {:?}",
        rt.state.error
    );
    assert!(!source.join("moved.txt").exists());
    assert_eq!(
        fs::read_to_string(destination.join("moved.txt")).unwrap(),
        "moved"
    );
    assert_eq!(
        fs::read_to_string(destination.join("stays.txt")).unwrap(),
        "stays"
    );
}

#[test]
fn a_cut_paste_of_folded_twins_moves_nothing() {
    let dir = fixture();
    let mut app = app(&dir);
    let other = dir.path().join("other");
    let destination = dir.path().join("destination");
    fs::create_dir(&other).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::write(dir.path().join("Notes.txt"), "root").unwrap();
    fs::write(other.join("notes.txt"), "other").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![dir.path().join("Notes.txt"), other.join("notes.txt")],
        true,
    ));
    let mut rt = runtime(app);
    rt.state.navigate(destination.clone());
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    let error = rt.state.error.as_deref().unwrap_or("");
    assert!(
        error.contains("both land") && error.contains("notes.txt"),
        "the folded twin is refused: {error}"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("Notes.txt")).unwrap(),
        "root"
    );
    assert_eq!(
        fs::read_to_string(other.join("notes.txt")).unwrap(),
        "other"
    );
    assert!(!destination.join("Notes.txt").exists());
    assert!(!destination.join("notes.txt").exists());
    assert!(rt.state.clipboard.as_ref().is_some_and(|held| held.cut));
}

#[test]
fn a_copy_batch_numbers_a_name_claimed_earlier_in_the_batch() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("beta")).unwrap();
    fs::write(dir.path().join("shared.txt"), "from the root").unwrap();
    fs::write(dir.path().join("alpha").join("shared.txt"), "from alpha").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            dir.path().join("shared.txt"),
            dir.path().join("alpha").join("shared.txt"),
        ],
        false,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("beta"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.is_none(),
        "numbering a batch collision is no error: {:?}",
        rt.state.error
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("shared.txt")).unwrap(),
        "from the root",
        "the first source keeps the name"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("shared copy.txt")).unwrap(),
        "from alpha",
        "the second is numbered against the first's claim, not left to clash on disk"
    );
    assert!(dir.path().join("shared.txt").exists());
    assert!(dir.path().join("alpha").join("shared.txt").exists());
}

#[test]
fn a_copy_batch_with_a_folder_for_its_own_destination_copies_nothing() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::write(dir.path().join("free.txt"), "free").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![dir.path().join("free.txt"), dir.path().join("alpha")],
        false,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("alpha"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|error| error.contains("into itself")),
        "the refusal is reported: {:?}",
        rt.state.error
    );
    assert!(
        !dir.path().join("alpha").join("free.txt").exists(),
        "the item ahead of the folder was not copied either"
    );
    assert!(dir.path().join("free.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_duplicate_preserves_mode_and_modified_time() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let dir = fixture();
    let mut app = app(&dir);
    let file_time = UNIX_EPOCH + Duration::from_secs(1_234_567);
    let dir_time = UNIX_EPOCH + Duration::from_secs(2_345_678);
    let stamp = |path: &Path, time: SystemTime, mode: u32| {
        fs::File::open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(time))
            .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };

    let source_file = dir.path().join("old.txt");
    fs::write(&source_file, "old").unwrap();
    stamp(&source_file, file_time, 0o640);
    let source_dir = dir.path().join("olddir");
    fs::create_dir(&source_dir).unwrap();
    let child = source_dir.join("child.txt");
    fs::write(&child, "child").unwrap();
    stamp(&child, file_time, 0o600);
    // Stamped after the child lands in it: filling a folder resets its time, so this is the
    // time a copy that stamps late must keep.
    stamp(&source_dir, dir_time, 0o751);

    app.reload();
    app.settle_scan();
    app.select_id("f:old.txt");
    app.listing.toggle("f:olddir");
    app.sync_focus();
    app.run_action(Action::Duplicate, &mut Tx::default());
    app.settle_scan();

    let copied_file = fs::metadata(dir.path().join("old copy.txt")).unwrap();
    assert_eq!(
        copied_file.mode() & 0o777,
        0o640,
        "the file copy keeps the source mode"
    );
    assert_eq!(
        copied_file.modified().unwrap(),
        file_time,
        "the file copy keeps the source modified time"
    );

    let copied_dir = dir.path().join("olddir copy");
    let dir_meta = fs::metadata(&copied_dir).unwrap();
    assert_eq!(
        dir_meta.mode() & 0o777,
        0o751,
        "the folder copy keeps the source mode"
    );
    assert_eq!(
        dir_meta.modified().unwrap(),
        dir_time,
        "the folder copy keeps the source modified time, stamped after its children landed"
    );
    assert_eq!(
        fs::read_to_string(copied_dir.join("child.txt")).unwrap(),
        "child"
    );
    assert_eq!(
        fs::metadata(copied_dir.join("child.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        file_time,
        "a child keeps its source modified time too"
    );
}

#[test]
fn duplicating_a_search_hit_copies_it_beside_the_hit_not_in_the_search_root() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("dup.txt"), "deep").unwrap();
    let mut app = app(&dir);
    let mut tx = Tx::default();

    app.search.text = "dup".into();
    app.apply_filter();
    app.settle_find();
    let hit = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "dup.txt")
        .map(|entry| entry.id.clone())
        .expect("the deep match is listed");
    app.select_id(&hit);
    app.run_action(Action::Duplicate, &mut tx);
    app.settle_scan();

    assert_eq!(
        fs::read_to_string(dir.path().join("alpha").join("dup copy.txt")).unwrap(),
        "deep",
        "the copy landed beside the hit"
    );
    assert!(
        !dir.path().join("dup copy.txt").exists(),
        "and not in the folder that was searched"
    );
}

#[test]
fn new_folder_in_a_chosen_folder_makes_it_there() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();

    app.new_folder_in(dir.path().join("alpha"), &mut tx);
    app.settle_scan();

    assert!(dir.path().join("alpha").join("New Folder").is_dir());
    assert!(!dir.path().join("New Folder").exists());
    assert!(
        app.listing.focused().is_none()
            || app.listing.focused().is_some_and(|id| id != "f:New Folder"),
        "nothing in the folder on screen is chosen for a folder made elsewhere"
    );
}

#[test]
fn duplicating_a_dotted_folder_keeps_the_dots_in_its_name() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    fs::create_dir(dir.path().join("photos.2024")).unwrap();
    app.reload();
    app.settle_scan();

    app.select_id("f:photos.2024");
    app.run_action(Action::Duplicate, &mut tx);

    assert!(
        dir.path().join("photos.2024 copy").is_dir(),
        "a folder's dots are its name, not an extension"
    );
    assert!(!dir.path().join("photos copy.2024").exists());
}

#[cfg(unix)]
#[test]
fn copying_a_link_copies_the_link_not_its_target() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    // A link to a folder, a link to a file, and a dangling link — all three rows are copied
    // below, and none may abort the batch or be followed.
    std::os::unix::fs::symlink("alpha", dir.path().join("dirlink")).unwrap();
    std::os::unix::fs::symlink("notes.md", dir.path().join("filelink")).unwrap();
    std::os::unix::fs::symlink("nowhere", dir.path().join("deadlink")).unwrap();
    app.reload();
    app.settle_scan();

    app.select_id("f:dirlink");
    app.listing.toggle("f:filelink");
    app.listing.toggle("f:deadlink");
    app.sync_focus();
    app.run_action(Action::Duplicate, &mut tx);
    app.settle_scan();

    for name in ["dirlink copy", "filelink copy", "deadlink copy"] {
        let copy = dir.path().join(name);
        assert!(
            copy.symlink_metadata().unwrap().file_type().is_symlink(),
            "{name} is still a link"
        );
    }
    assert_eq!(
        std::fs::read_link(dir.path().join("dirlink copy")).unwrap(),
        std::path::PathBuf::from("alpha"),
        "the stored target is kept verbatim"
    );
    assert_eq!(
        std::fs::read_link(dir.path().join("deadlink copy")).unwrap(),
        std::path::PathBuf::from("nowhere")
    );
}

#[test]
fn new_file_picks_a_free_name_and_selects_it() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();

    app.new_file(&mut tx);
    app.settle_scan();
    assert!(dir.path().join("New File.txt").is_file());
    assert_eq!(app.listing.focused(), Some("f:New File.txt"));
    assert_eq!(
        fs::read_to_string(dir.path().join("New File.txt")).unwrap(),
        ""
    );

    app.new_file(&mut tx);
    app.settle_scan();
    assert!(dir.path().join("New File 2.txt").is_file());
    assert_eq!(app.listing.focused(), Some("f:New File 2.txt"));
}

#[cfg(unix)]
#[test]
fn new_file_numbers_past_a_dangling_link_holding_its_name() {
    let dir = fixture();
    std::os::unix::fs::symlink("nowhere", dir.path().join("New File.txt")).unwrap();
    let mut app = app(&dir);
    let mut tx = Tx::default();

    app.new_file(&mut tx);
    app.settle_scan();

    assert!(dir.path().join("New File 2.txt").is_file());
    assert_eq!(app.listing.focused(), Some("f:New File 2.txt"));
    let held = dir.path().join("New File.txt");
    assert!(
        held.symlink_metadata().unwrap().file_type().is_symlink(),
        "the dangling link keeps its name"
    );
    assert_eq!(
        std::fs::read_link(&held).unwrap(),
        std::path::PathBuf::from("nowhere")
    );
    assert!(
        !dir.path().join("nowhere").exists(),
        "the new file was not written through the link"
    );
}

#[test]
fn folders_first_can_be_turned_off() {
    let dir = fixture();
    fs::create_dir(dir.path().join("zeta")).unwrap();
    let mut app = app(&dir);
    assert_eq!(
        names(&app).last(),
        Some(&"notes.md"),
        "folders sort above files"
    );

    app.toggle_setting(crate::settings::Setting::FoldersFirst);
    assert!(!app.config.folders_first);
    assert_eq!(
        names(&app).last(),
        Some(&"zeta"),
        "files come first when the setting is off"
    );
}

#[test]
fn a_folder_size_is_read_on_demand_and_forgotten_with_the_selection() {
    let dir = fixture();
    fs::create_dir(dir.path().join("alpha").join("inner")).unwrap();
    fs::write(dir.path().join("alpha").join("inner").join("a.txt"), "abc").unwrap();
    let mut app = app(&dir);

    app.select_id("f:alpha");
    assert!(
        app.folder_size.is_none(),
        "a folder's size is not read up front"
    );
    app.calculate_folder_size();
    assert!(
        app.folder_size.is_none(),
        "the press starts a walk on a worker instead of doing it in the frame"
    );
    assert!(app.settle_size(), "the finished walk lands");
    assert_eq!(
        app.folder_size,
        Some((3, 2)),
        "the button counts the file below and the folder around it"
    );

    app.select_id("f:notes.md");
    assert!(
        app.folder_size.is_none(),
        "choosing another row drops the old answer"
    );
}

#[test]
fn a_folder_size_that_lands_after_the_selection_moved_is_dropped() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("a.txt"), "abc").unwrap();
    let mut app = app(&dir);

    app.select_id("f:alpha");
    app.calculate_folder_size();
    app.select_id("f:notes.md");
    assert!(!app.settle_size(), "a stale walk is not taken");
    assert!(
        app.folder_size.is_none(),
        "another row never shows the size of the folder before it"
    );
}

#[test]
fn a_filter_that_hides_the_focused_folder_calls_off_its_walk() {
    let dir = fixture();
    fs::create_dir(dir.path().join("alpha").join("inner")).unwrap();
    let mut app = app(&dir);
    app.show_hidden = true;
    app.apply_filter();
    // Warm the index, so the search below finds its matches on the first pass instead of showing
    // nothing while the walk that builds it runs.
    app.search.text = "notes".into();
    app.apply_filter();
    app.settle_find();
    app.search.text.clear();
    app.apply_filter();
    app.select_id("f:alpha");
    app.calculate_folder_size();
    // A second row the filter still shows keeps its place in the selection.
    app.listing
        .set_selection(["f:alpha".to_owned(), "f:notes.md".to_owned()].into());
    let walks = app.size_walks_called_off();

    // A filter that hides another row leaves this one and its walk alone.
    app.toggle_hidden();
    assert_eq!(app.listing.focused(), Some("f:alpha"));
    assert_eq!(
        app.size_walks_called_off(),
        walks,
        "a filter that keeps the row keeps its walk"
    );
    app.toggle_hidden();

    app.search.text = "notes".into();
    app.apply_filter();
    assert!(
        app.listing.focused().is_none(),
        "the filter hid the row the walk was measuring"
    );
    assert_eq!(
        app.size_walks_called_off(),
        walks + 1,
        "hiding the focused row calls off its walk"
    );
    assert_eq!(
        app.listing.selected_ids(),
        vec!["f:notes.md".to_owned()],
        "the rows the filter still shows keep their selection"
    );
    assert!(!app.settle_size(), "no answer lands for the hidden row");
    assert!(app.folder_size.is_none());
}

#[test]
fn a_picture_previews_as_a_picture_and_not_as_its_bytes() {
    let dir = fixture();
    fs::write(dir.path().join("picture.png"), [0x89, b'P', b'N', b'G']).unwrap();
    fs::write(dir.path().join("drawing.svg"), "<svg/>").unwrap();
    let mut app = app(&dir);

    app.select_id("f:picture.png");
    assert!(
        matches!(app.preview, Some(crate::app::Preview::Image)),
        "a PNG is drawn rather than read as text"
    );
    app.select_id("f:drawing.svg");
    assert!(
        matches!(app.preview, Some(crate::app::Preview::Image)),
        "so is a vector drawing"
    );
    app.select_id("f:notes.md");
    app.settle_read();
    assert!(
        matches!(app.preview, Some(crate::app::Preview::Text(_))),
        "text still previews as text"
    );
}

#[test]
fn a_picture_previews_responsively_in_the_inspector() {
    let dir = fixture();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="200" height="100"><rect width="200" height="100"/></svg>"#;
    fs::write(dir.path().join("drawing.svg"), svg).unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.select_id("f:drawing.svg");
    app.settle_preview();

    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(rt.find("preview-stage").is_some(), "preview stage exists");
    let image_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("preview-image"))
        .expect("preview image exists");
    assert!(image_el.rect[2] > 0.0 && image_el.rect[3] > 0.0);
    let ratio = image_el.rect[2] / image_el.rect[3];
    assert!((ratio - 2.0).abs() < 0.05, "aspect ratio is kept: {ratio}");

    let initial_w = image_el.rect[2];

    rt.state.inspector.set_width(400.0);
    rt.frame(1.0);
    let widened_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("preview-image"))
        .unwrap();
    assert!(
        widened_el.rect[2] > initial_w,
        "image expands with wider inspector: {} -> {}",
        initial_w,
        widened_el.rect[2]
    );
}

// A window only redraws when poll lands something, so a preview must not land pending: the
// worker waits for Rune's mips, and the one frame that lands the picture can draw it.
#[test]
fn a_picture_lands_ready_to_draw() {
    let dir = fixture();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="200" height="100"><rect width="200" height="100"/></svg>"#;
    fs::write(dir.path().join("drawing.svg"), svg).unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.select_id("f:drawing.svg");

    assert!(
        app.settle_preview(),
        "landing the picture asks for a redraw"
    );
    let image = app.preview_image.as_ref().expect("the picture landed");
    assert!(image.is_ready(), "and it is ready for that frame to draw");
    assert!(
        !app.land_preview(),
        "a ready picture doesn't keep asking for frames"
    );
}

#[test]
fn a_picture_shows_a_decoding_state_and_handles_decoding_errors() {
    let dir = fixture();
    // A valid PNG signature with no chunks behind it: sniffed as PNG, then fails to decode.
    fs::write(dir.path().join("broken.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.select_id("f:broken.png");
    assert!(
        matches!(app.preview, Some(crate::app::Preview::Image)),
        "the picture starts in its decoding state"
    );
    assert!(
        app.preview_image.is_none() && app.preview_error.is_none(),
        "nothing has decoded or failed yet"
    );

    let mut rt = runtime(app);
    rt.frame(0.0);

    rt.state.settle_preview();
    assert!(
        rt.state.preview_error.is_some(),
        "a broken picture reports why it could not decode"
    );
    rt.frame(1.0);
    let error_text = rt.elements().into_iter().find(|e| {
        e.text
            .as_deref()
            .is_some_and(|t| t.contains("Could not decode picture"))
    });
    assert!(
        error_text.is_some(),
        "error note is shown for invalid picture"
    );
}

#[test]
fn the_other_common_picture_formats_decode_in_the_preview() {
    use image::codecs::bmp::BmpEncoder;
    use image::codecs::gif::GifEncoder;
    use image::codecs::ico::IcoEncoder;
    use image::codecs::tiff::TiffEncoder;
    use image::codecs::webp::WebPEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

    let dir = fixture();
    let file = |name: &str| std::fs::File::create(dir.path().join(name)).unwrap();
    let small = RgbaImage::from_pixel(64, 48, Rgba([200, 60, 30, 255]));
    let (w, h, raw) = (small.width(), small.height(), small.as_raw());
    let mut bmp = file("picture.bmp");
    BmpEncoder::new(&mut bmp)
        .encode(raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    GifEncoder::new(file("picture.gif"))
        .encode(raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    WebPEncoder::new_lossless(file("picture.webp"))
        .encode(raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    TiffEncoder::new(file("picture.tiff"))
        .write_image(raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    let mut ico = file("picture.ico");
    IcoEncoder::new(&mut ico)
        .write_image(raw, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    // A picture far bigger than the pane: the preview must shrink it rather than hand the whole
    // thing to Rune's mip chain.
    let large = RgbaImage::from_pixel(2000, 1000, Rgba([30, 160, 200, 255]));
    let mut large_bmp = file("large.bmp");
    BmpEncoder::new(&mut large_bmp)
        .encode(large.as_raw(), 2000, 1000, ExtendedColorType::Rgba8)
        .unwrap();

    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    for name in [
        "picture.bmp",
        "picture.gif",
        "picture.webp",
        "picture.tiff",
        "picture.ico",
    ] {
        app.select_id(&format!("f:{name}"));
        assert!(
            matches!(app.preview, Some(crate::app::Preview::Image)),
            "{name} previews as a picture"
        );
        app.settle_preview();
        assert!(
            app.preview_error.is_none(),
            "{name}: {:?}",
            app.preview_error
        );
        let image = app
            .preview_image
            .as_ref()
            .unwrap_or_else(|| panic!("{name} decoded"));
        assert_eq!(image.size(), Some([w, h]), "{name} keeps its size");
    }

    app.select_id("f:large.bmp");
    app.settle_preview();
    assert!(app.preview_error.is_none(), "{:?}", app.preview_error);
    let image = app
        .preview_image
        .as_ref()
        .expect("the large picture decoded");
    let [width, height] = image.size().expect("the large picture has a size");
    assert!(
        width <= 420 && height <= 420,
        "a big picture is decoded at the 1x preview size, not {width}×{height}"
    );
}

#[test]
fn a_large_picture_previews_at_the_device_scale() {
    use image::codecs::bmp::BmpEncoder;
    use image::{ExtendedColorType, Rgba, RgbaImage};

    let dir = fixture();
    let large = RgbaImage::from_pixel(1000, 500, Rgba([30, 160, 200, 255]));
    let mut file = std::fs::File::create(dir.path().join("large.bmp")).unwrap();
    BmpEncoder::new(&mut file)
        .encode(large.as_raw(), 1000, 500, ExtendedColorType::Rgba8)
        .unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.scale.set(1.0);
    app.select_id("f:large.bmp");
    app.settle_preview();
    assert_eq!(
        app.preview_image
            .as_ref()
            .expect("the 1x preview decoded")
            .size(),
        Some([420, 210]),
        "a 1x display decodes the preview at 420 px"
    );

    app.scale.set(2.0);
    let mut tx = rune::Tx::default();
    let redraw = crate::app::poll(&mut app, 0.0, &mut tx);
    assert!(redraw, "a scale change asks for a redraw");
    app.frame_built();
    app.settle_preview();
    assert_eq!(
        app.preview_image
            .as_ref()
            .expect("the 2x preview decoded")
            .size(),
        Some([840, 420]),
        "a scale change re-decodes the preview at 840 px"
    );
}

#[test]
fn a_stale_scale_answer_does_not_land() {
    use image::codecs::bmp::BmpEncoder;
    use image::{ExtendedColorType, Rgba, RgbaImage};

    let dir = fixture();
    let large = RgbaImage::from_pixel(1000, 500, Rgba([30, 160, 200, 255]));
    let mut file = std::fs::File::create(dir.path().join("large.bmp")).unwrap();
    BmpEncoder::new(&mut file)
        .encode(large.as_raw(), 1000, 500, ExtendedColorType::Rgba8)
        .unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    app.scale.set(1.0);
    app.select_id("f:large.bmp");
    app.scale.set(2.0);
    app.wait_preview();
    assert!(
        !app.land_preview(),
        "an answer decoded at the old scale does not land"
    );
    assert!(
        app.preview_image.is_none(),
        "the stale-resolution picture is not shown"
    );
}

// Tiny fixtures made with heif-enc and ffmpeg's AVIF muxer: a 64×48 still each.
#[test]
fn avif_and_heic_previews_decode() {
    let dir = fixture();
    fs::write(
        dir.path().join("photo.avif"),
        include_bytes!("fixtures/picture.avif"),
    )
    .unwrap();
    fs::write(
        dir.path().join("photo.heic"),
        include_bytes!("fixtures/picture.heic"),
    )
    .unwrap();
    let mut app = app(&dir);
    app.use_images(rune::ImageCache::new(std::sync::Arc::new(|| {})));
    for name in ["photo.avif", "photo.heic"] {
        app.select_id(&format!("f:{name}"));
        assert!(
            matches!(app.preview, Some(crate::app::Preview::Image)),
            "{name} previews as a picture"
        );
        app.settle_preview();
        assert!(
            app.preview_error.is_none(),
            "{name}: {:?}",
            app.preview_error
        );
        let image = app
            .preview_image
            .as_ref()
            .unwrap_or_else(|| panic!("{name} decoded"));
        assert_eq!(
            image.size(),
            Some([64, 48]),
            "{name} decoded at its own size"
        );
    }
}

#[cfg(unix)]
#[test]
fn making_an_alias_points_a_new_name_at_the_row() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.make_aliases();
    app.settle_scan();

    let alias = dir.path().join("file2 alias.txt");
    assert!(alias.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&alias).unwrap(), "two");
    assert_eq!(
        app.listing.focused(),
        Some("f:file2 alias.txt"),
        "the alias is chosen"
    );

    app.select_id("f:file2.txt");
    app.make_aliases();
    assert!(
        dir.path().join("file2 alias 2.txt").exists(),
        "a second alias numbers itself"
    );
}

#[cfg(unix)]
#[test]
fn an_alias_of_a_folder_opens_as_a_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:alpha");
    app.make_aliases();
    app.settle_scan();

    let alias = dir.path().join("alpha alias");
    assert!(alias.symlink_metadata().unwrap().file_type().is_symlink());
    assert!(alias.is_dir());
}

#[test]
fn a_copy_batch_of_folded_twins_numbers_the_second_arrival() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("beta")).unwrap();
    fs::write(dir.path().join("Notes.txt"), "from the root").unwrap();
    fs::write(dir.path().join("alpha").join("notes.txt"), "from alpha").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            dir.path().join("Notes.txt"),
            dir.path().join("alpha").join("notes.txt"),
        ],
        false,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("beta"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.is_none(),
        "numbering a folded twin is no error: {:?}",
        rt.state.error
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("Notes.txt")).unwrap(),
        "from the root",
        "the first source keeps the name"
    );
    let landed: Vec<String> = fs::read_dir(dir.path().join("beta"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !landed.iter().any(|name| name == "notes.txt"),
        "the second arrival did not land under the folded twin's name to overwrite it: {landed:?}"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("notes copy.txt")).unwrap(),
        "from alpha",
        "the second is numbered against the first's folded claim"
    );
    assert!(dir.path().join("Notes.txt").exists());
    assert!(dir.path().join("alpha").join("notes.txt").exists());
}

#[test]
fn pasting_a_folder_and_a_file_inside_it_copies_once_under_the_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("beta")).unwrap();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            dir.path().join("alpha"),
            dir.path().join("alpha").join("inner.txt"),
        ],
        false,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("beta"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.is_none(),
        "the descendant copies with its folder, not against it: {:?}",
        rt.state.error
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("alpha").join("inner.txt")).unwrap(),
        "inside",
        "the copy landed once, under the folder"
    );
    assert!(
        !dir.path().join("beta").join("inner.txt").exists(),
        "and did not stray to the destination's top level on its own"
    );
}

#[test]
fn pasting_a_cut_folder_and_a_file_inside_it_moves_once_under_the_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    fs::create_dir(dir.path().join("beta")).unwrap();
    fs::write(dir.path().join("alpha").join("inner.txt"), "inside").unwrap();
    app.clipboard = Some(crate::app::Clipboard::new(
        vec![
            dir.path().join("alpha"),
            dir.path().join("alpha").join("inner.txt"),
        ],
        true,
    ));

    let mut rt = runtime(app);
    rt.state.navigate(dir.path().join("beta"));
    rt.state.settle_scan();
    paste_via_key(&mut rt);

    assert!(
        rt.state.error.is_none(),
        "the descendant does not fail on the path its folder's move took: {:?}",
        rt.state.error
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("beta").join("alpha").join("inner.txt")).unwrap(),
        "inside",
        "the cut landed once, under the folder"
    );
    assert!(
        !dir.path().join("alpha").exists(),
        "the folder itself moved"
    );
    assert!(
        rt.state.clipboard.is_none(),
        "the landed cut is spent, as any landed cut is"
    );
}
