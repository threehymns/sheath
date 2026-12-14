//! The memo behind the footer's answer: a reading taken from the disk must not
//! outlive the disk state it was taken from.

use super::support::request;
use crate::app::pick::{Mode, Pick};
use crate::tests::helpers::*;

// No listing reload happens between the two answers: the memo key is unchanged, so
// only revalidating the typed path against the disk can pick the folder up.
#[test]
fn a_folder_answer_picks_up_a_typed_folder_created_after_it_was_cached() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.pick_name().text = "newfolder".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "not there yet, so the folder on screen is the answer"
    );

    std::fs::create_dir(dir.path().join("newfolder")).unwrap();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("newfolder")],
        "the folder the field names is the answer once it is there"
    );
}

#[test]
fn a_folder_answer_falls_back_when_its_typed_folder_is_deleted_after_caching() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.pick_name().text = "alpha".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(app.pick_answer(), [dir.path().join("alpha")]);

    std::fs::remove_dir(dir.path().join("alpha")).unwrap();
    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "a folder that has gone is no answer, so the one on screen stands again"
    );
}

#[test]
fn an_open_answer_picks_up_a_typed_file_created_and_deleted_after_caching() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.pick_name().text = "created.txt".to_owned();
    app.pick_name().mark_edited();
    assert!(app.pick_answer().is_empty(), "a name that is not there");

    let path = dir.path().join("created.txt");
    std::fs::write(&path, "x").unwrap();
    assert_eq!(app.pick_answer(), [path.clone()]);

    std::fs::remove_file(&path).unwrap();
    assert!(
        app.pick_answer().is_empty(),
        "a file that has gone answers nothing again"
    );
}

// The footer's disabled state reads the same memo: the typed-folder reading it
// enables Accept on must refresh with the answer, not stay as first cached.
#[test]
fn a_typed_folder_created_after_caching_enables_entering_it() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    app.pick_name().text = "newdir".to_owned();
    app.pick_name().mark_edited();
    assert!(app.pick_answer().is_empty());
    assert!(
        !app.pick_would_enter(),
        "there is no folder to step into yet"
    );

    std::fs::create_dir(dir.path().join("newdir")).unwrap();
    assert!(
        app.pick_would_enter(),
        "the folder the field names is there now, so Accept steps into it"
    );
    assert!(
        app.pick_answer().is_empty(),
        "a folder is entered, not answered"
    );
}

#[test]
fn a_save_answer_picks_up_a_parent_folder_created_after_caching() {
    let dir = fixture();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Save, false)));
    app.pick_name().text = "newdir/report".to_owned();
    app.pick_name().mark_edited();
    assert!(
        app.pick_answer().is_empty(),
        "the folder to save into is not there yet"
    );

    std::fs::create_dir(dir.path().join("newdir")).unwrap();
    assert_eq!(
        app.pick_answer(),
        [dir.path().join("newdir").join("report")],
        "the name answers once its folder is there"
    );
}
