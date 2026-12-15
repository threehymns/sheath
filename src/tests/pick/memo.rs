//! The memo behind the footer's answer: a reading taken from the disk must not
//! outlive the disk state it was taken from.

use super::support::request;
use crate::app::pick::{Mode, Pick, set_after_compute_hook};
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

// Normalizing `link/../target` resolves through the link, so the path it
// names depends on where the link points, not only on the path the reading
// consulted. Retargeting the link must move the answer even though the
// resolved path it first named is still a folder.
#[cfg(unix)]
#[test]
fn a_typed_answer_follows_a_link_retargeted_after_it_was_cached() {
    let dir = fixture();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    for base in [&a, &b] {
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::create_dir(base.join("target")).unwrap();
    }
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(a.join("sub"), &link).unwrap();

    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.pick_name().text = "link/../target".to_owned();
    app.pick_name().mark_edited();
    assert_eq!(
        app.pick_answer(),
        [std::fs::canonicalize(&a).unwrap().join("target")],
        "`link/../target` walks out of the folder the link points at"
    );

    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(b.join("sub"), &link).unwrap();
    assert_eq!(
        app.pick_answer(),
        [std::fs::canonicalize(&b).unwrap().join("target")],
        "the link points into b now, so the answer follows it there"
    );
}

// The deterministic stand-in for the compute-window race: the hook runs
// inside `pick_answer` after the answer was computed from a folder that was
// not there and before the reading is stored, which is exactly the window
// a create landing in it must not be recorded into. No timing is involved.
#[test]
fn a_folder_created_while_the_answer_is_computed_is_the_next_answer() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("b")).unwrap();
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    app.pick_name().text = "b/new".to_owned();
    app.pick_name().mark_edited();

    let new = dir.path().join("b").join("new");
    set_after_compute_hook({
        let new = new.clone();
        move || std::fs::create_dir(new).unwrap()
    });
    assert_eq!(
        app.pick_answer(),
        [dir.path().to_path_buf()],
        "computed before the folder existed, so the folder on screen answered"
    );
    assert_eq!(
        app.pick_answer(),
        [new],
        "created while the answer was computed, so that reading is stale and the folder is the answer"
    );
}

// The hook above is scoped to the test thread that armed it: another test's
// `pick_answer` runs on its own thread in parallel, and must neither consume
// this test's hook nor miss its own answer to it. The other thread is joined
// before anything is asserted, so the ordering is exact, not a race.
#[test]
fn an_armed_after_compute_hook_runs_only_on_the_thread_that_armed_it() {
    let dir = fixture();
    std::fs::create_dir(dir.path().join("b")).unwrap();
    let mut armed_app = app(&dir);
    armed_app.pick = Some(Pick::new(&request(Mode::Folder, false)));
    armed_app.pick_name().text = "b/new".to_owned();
    armed_app.pick_name().mark_edited();

    let new = dir.path().join("b").join("new");
    set_after_compute_hook({
        let new = new.clone();
        move || std::fs::create_dir(new).unwrap()
    });

    std::thread::spawn(|| {
        let dir = fixture();
        let mut app = app(&dir);
        app.pick = Some(Pick::new(&request(Mode::Folder, false)));
        app.pick_name().text = "alpha".to_owned();
        app.pick_name().mark_edited();
        assert_eq!(app.pick_answer(), [dir.path().join("alpha")]);
    })
    .join()
    .unwrap();
    assert!(
        !new.exists(),
        "the other thread's answer must not run this test's hook"
    );
    assert_eq!(
        armed_app.pick_answer(),
        [dir.path().to_path_buf()],
        "computed before the folder existed, so the folder on screen answered"
    );
    assert_eq!(
        armed_app.pick_answer(),
        [new],
        "created while the answer was computed, so that reading is stale and the folder is the answer"
    );
}
