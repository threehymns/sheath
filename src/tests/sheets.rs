use super::helpers::*;
use crate::app::SheetKind;
use crate::keybinds::Action;
use rune::{Key, KeyEvent, Mods, Tx};
use std::fs;

#[test]
fn renaming_moves_the_file_and_selects_the_new_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.begin_rename();
    app.sheet.as_mut().unwrap().edit.replace_text("renamed.md");
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none());
    assert!(!dir.path().join("notes.md").exists());
    assert!(dir.path().join("renamed.md").exists());
    assert_eq!(app.listing.focused().as_deref(), Some("f:renamed.md"));
}

#[test]
fn renaming_onto_an_existing_name_keeps_the_sheet_open_with_an_error() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.begin_rename();
    app.sheet.as_mut().unwrap().edit.replace_text("file2.txt");
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    assert!(
        sheet
            .error
            .as_deref()
            .is_some_and(|e| e.contains("already exists"))
    );
    assert!(dir.path().join("notes.md").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("file2.txt")).unwrap(),
        "two"
    );
}

#[test]
fn moving_puts_the_file_in_the_destination_folder() {
    let dir = fixture();
    let mut app = app(&dir);
    let destination = dir.path().join("moved");
    fs::create_dir(&destination).unwrap();

    app.select_id("f:file2.txt");
    app.begin_move();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(destination.display().to_string());
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none());
    assert!(!dir.path().join("file2.txt").exists());
    assert_eq!(
        fs::read_to_string(destination.join("file2.txt")).unwrap(),
        "two"
    );
    assert!(app.listing.focused().is_none());
}

#[test]
fn moving_to_the_folder_the_item_is_already_in_is_a_no_op() {
    let dir = fixture();
    let mut app = app(&dir);

    app.select_id("f:file2.txt");
    app.begin_move();
    // The sheet opens on the folder on screen; submitting it unchanged asks to move the file
    // onto itself.
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none(), "the sheet closes without an error");
    assert_eq!(
        fs::read_to_string(dir.path().join("file2.txt")).unwrap(),
        "two"
    );
}

#[test]
fn renaming_a_search_hit_keeps_the_renamed_row_chosen() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("notes-deep.txt"), "deep").unwrap();
    let mut app = app(&dir);

    app.search.text = "notes".into();
    app.apply_filter();
    app.settle_find();
    let hit = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "notes-deep.txt")
        .map(|entry| entry.id.clone())
        .expect("the deep match is listed");
    assert_eq!(hit, "f:alpha:notes-deep.txt");
    app.select_id(&hit);
    app.begin_rename();
    // Still matches the query, so the row is in the results the find lands next.
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text("notes-renamed.txt");
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();
    app.settle_find();

    assert!(dir.path().join("alpha").join("notes-renamed.txt").is_file());
    assert_eq!(
        app.listing.focused(),
        Some("f:alpha:notes-renamed.txt"),
        "the renamed hit stays chosen under its search id, not a bare name"
    );
}

#[test]
fn moving_a_folder_into_itself_is_rejected() {
    let dir = fixture();
    let mut app = app(&dir);
    let inside = dir.path().join("alpha");
    fs::create_dir(inside.join("child")).unwrap();

    app.select_id("f:alpha");
    app.begin_move();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(inside.join("child").display().to_string());
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    assert!(sheet.error.as_deref().is_some_and(|e| e.contains("itself")));
    assert!(dir.path().join("alpha").is_dir());
}

#[test]
fn the_trash_sheet_asks_before_deleting_and_closes_without_touching_the_file() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file10.txt");
    app.begin_trash();
    let sheet = app.sheet.as_ref().expect("trash confirmation opens");
    assert_eq!(sheet.name, "file10.txt");
    app.close_sheet();
    assert!(app.sheet.is_none());
    assert!(dir.path().join("file10.txt").exists());
}

#[test]
fn escape_dismisses_the_trash_confirmation() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.begin_trash();
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(rt.find("trash-dialog").is_some());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert!(rt.state.sheet.is_none());
    assert!(dir.path().join("file2.txt").exists());
}

#[test]
fn moving_a_selection_moves_every_selected_row() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    let destination = dir.path().join("moved");
    fs::create_dir(&destination).unwrap();

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    rt.state.begin_move();
    let sheet = rt.state.sheet.as_mut().expect("the move sheet opens");
    assert_eq!(sheet.targets.len(), 3);
    sheet.edit.replace_text(destination.display().to_string());
    rt.state.submit_sheet(&mut Tx::default());

    assert!(rt.state.sheet.is_none(), "the sheet closes");
    assert!(!dir.path().join("file2.txt").exists());
    assert!(!dir.path().join("file10.txt").exists());
    assert!(!dir.path().join("notes.md").exists());
    for name in ["file2.txt", "file10.txt", "notes.md"] {
        assert!(destination.join(name).exists(), "{name} moved");
    }
    assert!(dir.path().join("alpha").is_dir(), "the folder stayed put");
}

#[test]
fn the_trash_sheet_covers_the_whole_selection() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    rt.state.begin_trash();
    rt.invalidate();
    rt.frame(0.1);

    let sheet = rt.state.sheet.as_ref().expect("the confirmation opens");
    assert_eq!(sheet.name, "3 items");
    assert_eq!(sheet.targets.len(), 3);
    assert!(rt.find("trash-dialog").is_some());
    for name in ["file2.txt", "file10.txt", "notes.md"] {
        assert!(dir.path().join(name).exists());
    }
}

#[test]
fn renaming_needs_a_row_and_batches_a_whole_selection() {
    let dir = fixture();
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);

    assert!(
        !rt.state.action_enabled(Action::Rename),
        "there is nothing to rename yet"
    );
    click(&mut rt, "f:file2.txt");
    click_with(&mut rt, "f:notes.md", shift());
    assert!(rt.state.action_enabled(Action::Rename));

    rt.key(KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    });
    rt.frame(0.1);
    assert_eq!(
        rt.state.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::RenameMany),
        "F2 renames the whole selection together"
    );
    assert_eq!(rt.state.selection_len(), 3);
}

#[test]
fn the_delete_key_asks_before_trashing() {
    let dir = fixture();
    let mut app = app(&dir);
    let mut tx = Tx::default();
    app.select_id("f:file2.txt");
    let delete = KeyEvent {
        key: Key::Delete,
        mods: Mods::default(),
    };
    assert!(crate::app::on_key(&mut app, &delete, &mut tx));
    assert_eq!(app.sheet.as_ref().map(|s| s.kind), Some(SheetKind::Trash));
    assert_eq!(
        app.sheet.as_ref().map(|s| s.name.clone()),
        Some("file2.txt".into())
    );
    assert!(dir.path().join("file2.txt").exists());
}

#[test]
fn go_to_folder_opens_the_typed_path() {
    let dir = fixture();
    let mut app = app(&dir);
    let target = dir.path().join("alpha");

    app.begin_go_to();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Navigate)
    );
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(target.display().to_string());
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none());
    assert_eq!(app.cwd, target);
}

#[test]
fn go_to_folder_keeps_the_sheet_open_when_the_path_is_not_a_folder() {
    let dir = fixture();
    let mut app = app(&dir);

    app.begin_go_to();
    app.sheet.as_mut().unwrap().edit.replace_text("nowhere");
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    assert!(sheet.error.as_deref().is_some_and(|e| e.contains("folder")));
    assert_eq!(app.cwd, dir.path());
}

#[test]
fn rename_starts_on_the_name_and_leaves_the_extension_alone() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.begin_rename();

    let sheet = app.sheet.as_ref().expect("the rename sheet is up");
    assert_eq!(sheet.edit.text, "notes.md");
    assert_eq!(
        (sheet.edit.anchor, sheet.edit.focus),
        (0, 5),
        "“notes” is chosen and the extension is still there to keep"
    );

    app.close_sheet();
    app.select_id("f:alpha");
    app.begin_rename();
    let sheet = app.sheet.as_ref().expect("the rename sheet is up");
    assert_eq!(
        sheet.edit.focus,
        "alpha".len(),
        "a folder name has no extension to keep"
    );
}

#[test]
fn deleting_for_good_asks_first_and_then_leaves_nothing_behind() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");

    app.begin_delete();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(crate::app::SheetKind::Delete),
        "the setting asks before deleting"
    );
    assert!(
        dir.path().join("file2.txt").exists(),
        "and nothing is gone yet"
    );
    app.close_sheet();

    app.config.confirm_delete = false;
    app.begin_delete();
    assert!(
        app.sheet.is_none(),
        "the question is skipped when it is off"
    );
    assert!(!dir.path().join("file2.txt").exists());
    assert!(
        app.error.is_none(),
        "deleting a file it can write leaves no error: {:?}",
        app.error
    );
}

#[test]
fn a_partial_delete_reloads_first_and_says_how_many_finished() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();

    app.begin_delete();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(crate::app::SheetKind::Delete),
        "the delete sheet opens for the pair"
    );
    // The second row in listing order vanishes from disk before the sheet submits; the
    // listing on screen still shows it, so deleting it fails after the first succeeds.
    fs::remove_file(dir.path().join("file10.txt")).unwrap();
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open on failure");
    let error = sheet.error.as_deref().expect("the failure is shown");
    assert!(
        error.starts_with("Deleted 1 of 2; 1 failed:"),
        "the error names the completed count: {error}"
    );
    assert!(
        error.contains("Couldn’t delete “file10.txt”"),
        "and the item that failed: {error}"
    );
    assert!(
        !dir.path().join("file2.txt").exists(),
        "the first item was deleted before the failure"
    );

    app.settle_scan();
    assert!(
        !names(&app).contains(&"file2.txt"),
        "the listing reloaded before the error propagated, so the deleted row is gone: {:?}",
        names(&app)
    );
}

#[test]
fn renaming_several_rows_numbers_them_in_the_order_they_read() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();
    app.listing.toggle("f:notes.md");
    app.sync_focus();

    app.begin_rename();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(crate::app::SheetKind::RenameMany),
        "several rows open the batch sheet"
    );
    assert_eq!(app.sheet.as_ref().unwrap().edit.text, "Item");
    app.sheet_edit().text = "Photo".into();
    app.submit_sheet(&mut rune::Tx::default());
    app.settle_scan();

    assert!(dir.path().join("Photo 1.txt").exists());
    assert!(dir.path().join("Photo 2.txt").exists());
    assert!(
        dir.path().join("Photo 3.md").exists(),
        "each row keeps its own extension"
    );
    assert_eq!(app.selection_len(), 3, "the renamed rows stay chosen");
}
