//! Paste worker tests: the press returns before the transfer lands, and a
//! landing after navigation spends its effect but not the old folder's landing.

use super::*;
use crate::settings::Settings;

#[test]
fn a_duplicate_press_returns_before_the_transfer_lands() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    for i in 0..200 {
        std::fs::write(tree.join(format!("file{i:03}.txt")), "x").unwrap();
    }
    let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
    app.settle_scan();
    app.select_id("f:tree");

    app.duplicate_selection();

    // The copy is in flight (or landed but not yet taken by a poll): the press
    // itself has not finished anything the listing can show.
    assert!(
        app.is_paste_pending(),
        "the duplicate is the worker's, not the press's"
    );
    assert!(
        !app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "tree copy"),
        "no landed copy in the listing yet"
    );

    app.settle_paste();
    assert_eq!(
        std::fs::read_dir(dir.path().join("tree copy"))
            .unwrap()
            .count(),
        200,
        "the worker copied the tree"
    );
    assert_eq!(
        app.listing.focused(),
        Some("f:tree copy"),
        "the landing selected the copy"
    );
}

#[test]
fn a_transfer_landing_after_navigation_spends_its_effect_but_not_the_old_folders_landing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.select_id("f:notes.md");

    app.duplicate_selection();
    // Leave the folder the duplicate started in before its worker lands.
    app.navigate(alpha.clone());
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(root.join("notes copy.md")).unwrap(),
        "notes",
        "the copy landed beside its source anyway"
    );
    assert_eq!(app.cwd, alpha, "still in the folder navigated to");
    assert_eq!(app.error, None, "no banner owed by the folder left behind");
    assert_eq!(
        app.listing.focused(),
        None,
        "the old folder's selection was not installed here"
    );
}
