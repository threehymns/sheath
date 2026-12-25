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
    assert_eq!(app.listing.focused(), Some("f:renamed.md"));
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
fn move_sheet_offers_a_shared_folder_for_a_selection_in_one_folder() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-one.txt"), "one").unwrap();
    fs::write(dir.path().join("alpha").join("alpha-two.txt"), "two").unwrap();
    let mut app = app(&dir);
    app.search.text = "alpha-".into();
    app.apply_filter();
    app.settle_find();
    app.select_id("f:alpha:alpha-one.txt");
    app.listing.toggle("f:alpha:alpha-two.txt");
    app.sync_focus();

    app.begin_move();
    let sheet = app.sheet.as_ref().expect("the move sheet opens");
    assert_eq!(sheet.kind, SheetKind::Move);
    assert_eq!(
        sheet.edit.text,
        dir.path().join("alpha").display().to_string()
    );
}

#[test]
fn move_sheet_uses_the_current_folder_when_selected_rows_have_different_parents() {
    let dir = fixture();
    fs::create_dir(dir.path().join("bravo")).unwrap();
    fs::write(dir.path().join("alpha").join("shared-a.txt"), "a").unwrap();
    fs::write(dir.path().join("bravo").join("shared-b.txt"), "b").unwrap();
    let mut app = app(&dir);
    app.search.text = "shared-".into();
    app.apply_filter();
    app.settle_find();
    app.select_id("f:alpha:shared-a.txt");
    app.listing.toggle("f:bravo:shared-b.txt");
    app.sync_focus();

    app.begin_move();
    let sheet = app.sheet.as_ref().expect("the move sheet opens");
    assert_eq!(sheet.kind, SheetKind::Move);
    assert_eq!(sheet.edit.text, dir.path().display().to_string());
}

#[test]
fn move_sheet_handles_a_large_selection_across_many_folders() {
    let dir = fixture();
    for i in 0..64 {
        let parent = dir.path().join(format!("parent-{i:02}"));
        fs::create_dir(&parent).unwrap();
        fs::write(parent.join(format!("hit-{i:02}.txt")), "x").unwrap();
    }
    let mut app = app(&dir);
    app.search.text = "hit-".into();
    app.apply_filter();
    app.settle_find();
    let hits: std::collections::BTreeSet<String> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .filter(|entry| !entry.is_dir && entry.name.starts_with("hit-"))
        .map(|entry| entry.id.clone())
        .collect();
    assert_eq!(hits.len(), 64);
    app.listing.set_selection(hits);
    app.sync_focus();
    assert_eq!(app.selection_len(), 64);

    app.begin_move();
    let sheet = app.sheet.as_ref().expect("the move sheet opens");
    assert_eq!(sheet.kind, SheetKind::Move);
    assert_eq!(sheet.edit.text, dir.path().display().to_string());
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

/// Selects the `alpha` folder and the `alpha-note.txt` inside it, as a search for "alpha"
/// lists them together: the ancestor-and-descendant shape these tests exercise.
fn select_alpha_and_its_note(app: &mut crate::app::App) {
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
    assert_eq!(app.selection_len(), 2, "the folder and the match inside it");
}

#[test]
fn deleting_a_folder_and_a_match_inside_it_deletes_once_without_an_error() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let mut app = app(&dir);
    app.config.confirm_delete = false;
    select_alpha_and_its_note(&mut app);

    app.begin_delete();
    app.settle_scan();

    assert!(
        app.error.is_none(),
        "the descendant does not fail on the folder's path: {:?}",
        app.error
    );
    assert!(
        !dir.path().join("alpha").exists(),
        "the folder went once, whole"
    );
}

#[test]
fn trashing_a_folder_and_a_match_inside_it_trashes_once_without_an_error() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let mut app = app(&dir);
    app.config.confirm_trash = false;
    select_alpha_and_its_note(&mut app);

    app.begin_trash();
    app.settle_scan();

    assert!(
        app.error.is_none(),
        "the descendant does not fail on the folder's path: {:?}",
        app.error
    );
    assert!(
        !dir.path().join("alpha").exists(),
        "the folder went once, whole"
    );
}

#[test]
fn moving_a_folder_and_a_match_inside_it_moves_once_under_the_folder() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let destination = dir.path().join("moved");
    fs::create_dir(&destination).unwrap();
    let mut app = app(&dir);
    select_alpha_and_its_note(&mut app);

    app.begin_move();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(destination.display().to_string());
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none(), "the move lands whole: {:?}", app.error);
    assert_eq!(
        fs::read_to_string(destination.join("alpha").join("alpha-note.txt")).unwrap(),
        "inside",
        "the match travelled inside its folder"
    );
    assert!(
        !destination.join("alpha-note.txt").exists(),
        "and did not also move on its own"
    );
    assert!(!dir.path().join("alpha").exists());
}

#[test]
fn renaming_a_folder_and_a_match_inside_it_renames_the_deepest_first() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let mut app = app(&dir);
    select_alpha_and_its_note(&mut app);

    app.begin_rename();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::RenameMany),
        "the pair renames together"
    );
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(
        app.sheet.is_none(),
        "the descendant renamed before its folder moved it: {:?}",
        app.error
    );
    assert!(!dir.path().join("alpha").exists());
    let renamed_folder = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .find(|entry| {
            entry.path().is_dir() && entry.file_name().to_string_lossy().starts_with("Item")
        })
        .expect("the folder took its batch name");
    let renamed_note = fs::read_dir(renamed_folder.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .find(|entry| entry.path().is_file())
        .expect("the match inside it kept its place");
    assert!(
        renamed_note
            .file_name()
            .to_string_lossy()
            .starts_with("Item"),
        "under its own batch name: {:?}",
        renamed_note.file_name()
    );
    assert_eq!(fs::read_to_string(renamed_note.path()).unwrap(), "inside");
}

#[test]
fn renaming_a_folder_and_its_match_keeps_both_chosen_when_the_query_still_matches() {
    let dir = fixture();
    fs::write(dir.path().join("alpha").join("alpha-note.txt"), "inside").unwrap();
    let mut app = app(&dir);
    select_alpha_and_its_note(&mut app);

    app.begin_rename();
    app.sheet.as_mut().unwrap().edit.replace_text("alpha2");
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();
    app.settle_find();

    assert!(app.sheet.is_none(), "the pair renamed: {:?}", app.error);
    // Both landed rows match the still-open "alpha" search. The descendant's landed id
    // carries its folder's NEW name; a pending id built from the original parent path
    // would name the old folder and prune, leaving only the folder chosen.
    assert!(
        app.is_selected("f:alpha2 1"),
        "the renamed folder is chosen again"
    );
    assert!(
        app.is_selected("f:alpha2 1:alpha2 2.txt"),
        "the match inside it is chosen under its new folder's id"
    );
}

#[test]
fn renaming_trims_the_typed_name() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.begin_rename();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text("  renamed.md  ");
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(
        app.sheet.is_none(),
        "the trimmed name renames: {:?}",
        app.error
    );
    assert!(
        dir.path().join("renamed.md").is_file(),
        "no typed spaces survive into the name on disk"
    );
    assert_eq!(app.listing.focused(), Some("f:renamed.md"));
}

#[cfg(unix)]
#[test]
fn renaming_onto_a_dangling_link_is_refused() {
    let dir = fixture();
    std::os::unix::fs::symlink("nowhere", dir.path().join("dangling")).unwrap();
    let mut app = app(&dir);
    app.select_id("f:notes.md");
    app.begin_rename();
    app.sheet.as_mut().unwrap().edit.replace_text("dangling");
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    assert!(
        sheet
            .error
            .as_deref()
            .is_some_and(|e| e.contains("already exists")),
        "a dangling link still holds its name: {:?}",
        sheet.error
    );
    assert!(dir.path().join("notes.md").is_file());
    assert!(
        dir.path()
            .join("dangling")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link was not written through or replaced"
    );
}

#[test]
fn a_partial_move_reloads_first_and_says_how_many_finished() {
    let dir = fixture();
    let destination = dir.path().join("moved");
    fs::create_dir(&destination).unwrap();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();

    app.begin_move();
    app.sheet
        .as_mut()
        .unwrap()
        .edit
        .replace_text(destination.display().to_string());
    // As in the partial-delete test, the second row vanishes before the sheet submits.
    fs::remove_file(dir.path().join("file10.txt")).unwrap();
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open on failure");
    let error = sheet.error.as_deref().expect("the failure is shown");
    assert!(
        error.starts_with("Moved 1 of 2; 1 failed:"),
        "the error names the completed count: {error}"
    );
    assert!(
        error.contains("Couldn’t move “file10.txt”"),
        "and the item that failed: {error}"
    );
    assert_eq!(
        fs::read_to_string(destination.join("file2.txt")).unwrap(),
        "two",
        "the first item moved before the failure"
    );

    app.settle_scan();
    assert!(
        !names(&app).contains(&"file2.txt"),
        "the listing reloaded before the error propagated, so the moved row is gone: {:?}",
        names(&app)
    );
}

#[test]
fn a_partial_rename_many_reloads_first_and_says_how_many_finished() {
    let dir = fixture();
    let mut app = app(&dir);
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();

    app.begin_rename();
    app.sheet_edit().text = "Photo".into();
    fs::remove_file(dir.path().join("file10.txt")).unwrap();
    app.submit_sheet(&mut Tx::default());

    let sheet = app.sheet.as_ref().expect("the sheet stays open on failure");
    let error = sheet.error.as_deref().expect("the failure is shown");
    assert!(
        error.starts_with("Renamed 1 of 2; 1 failed:"),
        "the error names the completed count: {error}"
    );
    assert!(
        error.contains("Couldn’t rename “file10.txt”"),
        "and the item that failed: {error}"
    );
    assert!(
        dir.path().join("Photo 1.txt").exists(),
        "the first item renamed before the failure"
    );

    app.settle_scan();
    assert!(
        !names(&app).contains(&"file2.txt"),
        "the listing reloaded before the error propagated, so the renamed row is gone: {:?}",
        names(&app)
    );
}
