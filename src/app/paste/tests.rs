//! Paste worker tests: the press returns before the transfer lands, and a
//! landing after navigation spends its effect but not the old folder's landing.

use super::*;
use crate::keybinds::Action;
use crate::settings::Settings;
use rune::{Key, Tx};
use std::path::{Path, PathBuf};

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

/// A folder of `count` small files: a transfer slow enough for a test to act in the
/// window between a press and its landing.
fn tree(dir: &Path, name: &str, count: usize) -> PathBuf {
    let tree = dir.join(name);
    std::fs::create_dir(&tree).unwrap();
    for i in 0..count {
        std::fs::write(tree.join(format!("file{i:03}.txt")), "x").unwrap();
    }
    tree
}

#[test]
fn duplicating_twice_before_the_first_copy_lands_numbers_the_second() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path(), "tree", 200);
    let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
    app.settle_scan();
    app.select_id("f:tree");

    app.duplicate_selection();
    app.duplicate_selection();
    app.settle_paste();

    for name in ["tree copy", "tree copy 2"] {
        assert_eq!(
            std::fs::read_dir(dir.path().join(name)).unwrap().count(),
            200,
            "{name} landed whole"
        );
    }
    assert_eq!(app.error, None, "no duplicate failed: {:?}", app.error);
}

#[test]
fn a_queued_duplicate_refuses_a_replacement_at_the_chosen_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    tree(&root, "tree", 200);
    std::fs::write(root.join("notes.md"), "chosen").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    // A slow duplicate keeps the worker busy while the notes duplicate queues behind it.
    app.select_id("f:tree");
    app.duplicate_selection();
    app.select_id("f:notes.md");
    app.duplicate_selection();
    // The chosen file is renamed away and a different file takes its path.
    std::fs::rename(root.join("notes.md"), root.join("renamed.md")).unwrap();
    std::fs::write(root.join("notes.md"), "replacement").unwrap();
    app.settle_paste();

    assert!(
        !root.join("notes copy.md").exists(),
        "the replacement was not copied"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("renamed.md")).unwrap(),
        "chosen"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("notes.md")).unwrap(),
        "replacement",
        "the replacement itself is left alone"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("changed")),
        "the stale source is reported: {:?}",
        app.error
    );
}

#[test]
fn a_queued_cut_refuses_a_replacement_at_the_source_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(root.join("report.txt"), "chosen").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(vec![root.join("report.txt")], true),
    );
    std::fs::rename(root.join("report.txt"), root.join("moved.txt")).unwrap();
    std::fs::write(root.join("report.txt"), "replacement").unwrap();
    app.settle_paste();

    assert!(
        !alpha.join("report.txt").exists(),
        "the replacement was not moved"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("moved.txt")).unwrap(),
        "chosen"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("report.txt")).unwrap(),
        "replacement",
        "the replacement itself is left alone"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("changed")),
        "the stale source is reported: {:?}",
        app.error
    );
}

#[test]
fn a_cut_refuses_a_destination_that_appears_while_the_batch_moves() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let dest = root.join("dest");
    std::fs::create_dir(&dest).unwrap();
    let mut paths = Vec::new();
    for i in 0..3000 {
        let path = root.join(format!("f{i:04}.txt"));
        std::fs::write(&path, format!("src{i}")).unwrap();
        paths.push(path);
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.paster.request_paste(
        root.clone(),
        dest.clone(),
        crate::app::Clipboard::new(paths, true),
    );

    // As soon as the batch's first move lands, take the last item's destination name
    // for a different file, as a rename in the destination folder would.
    let last = dest.join("f2999.txt");
    for _ in 0..10_000_000 {
        if dest.join("f0000.txt").exists() {
            break;
        }
        std::hint::spin_loop();
    }
    std::fs::write(&last, "occupant").unwrap();
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(&last).unwrap(),
        "occupant",
        "the file that took the destination name was not replaced by the cut"
    );
}

#[test]
fn a_landed_answer_is_not_reaped_before_it_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("a.txt"), "a").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.paster.request_paste(
        root.clone(),
        root.clone(),
        crate::app::Clipboard::new(vec![root.join("a.txt")], false),
    );
    app.paster.request_paste(
        root.clone(),
        root.clone(),
        crate::app::Clipboard::new(vec![root.join("a.txt")], false),
    );

    // Wait until the worker has landed its answer in the slot, still untaken, with the
    // second transfer queued behind it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.paster.jobs.has_ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "the worker never landed"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        !app.paster.reap_empty(),
        "the landed answer stays until take consumes it"
    );
    assert!(app.paster.jobs.has_ready(), "and is still there to take");
    app.settle_paste();
}

#[test]
fn closing_the_window_runs_an_accepted_transfer_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path(), "tree", 1000);
    let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
    app.settle_scan();
    app.select_id("f:tree");
    app.duplicate_selection();
    assert!(app.is_paste_pending(), "the duplicate is in flight");

    let mut tx = Tx::default();
    crate::app::on_close(&mut app, &mut tx);

    assert!(
        !app.is_paste_pending(),
        "the close drained the transfer instead of exiting inside it"
    );
    let copied = dir.path().join("tree copy");
    assert_eq!(
        std::fs::read_dir(&copied).unwrap().count(),
        1000,
        "the copy is whole, not partial"
    );
    assert_eq!(
        std::fs::read_to_string(copied.join("file999.txt")).unwrap(),
        "x"
    );
}

#[test]
fn a_failed_transfer_error_survives_leaving_and_returning_to_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.select_id("f:notes.md");
    app.duplicate_selection();
    std::fs::remove_file(root.join("notes.md")).unwrap();
    app.navigate(alpha.clone());
    app.settle_paste();
    assert_eq!(app.error, None, "no banner in the folder moved to");

    app.navigate(root.clone());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("notes.md")),
        "the deferred error shows on return: {:?}",
        app.error
    );
}

#[test]
fn one_folders_deferred_error_does_not_replace_anothers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    std::fs::create_dir(&alpha).unwrap();
    std::fs::create_dir(&beta).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(root.join("afile.txt"), "a").unwrap();
    std::fs::write(alpha.join("bfile.txt"), "b").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.select_id("f:afile.txt");
    app.duplicate_selection();
    std::fs::remove_file(root.join("afile.txt")).unwrap();
    app.navigate(alpha.clone());
    app.settle_scan();
    app.select_id("f:bfile.txt");
    app.duplicate_selection();
    std::fs::remove_file(alpha.join("bfile.txt")).unwrap();
    app.navigate(beta.clone());
    app.settle_paste();

    app.navigate(root.clone());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("afile")),
        "the root folder's error waited for it: {:?}",
        app.error
    );
    app.navigate(alpha.clone());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("bfile")),
        "the alpha folder's error waited for it too: {:?}",
        app.error
    );
}

#[test]
fn a_duplicated_search_hit_reloads_the_hit_folder_the_window_moved_to() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let deep = root.join("deep");
    std::fs::create_dir(&deep).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(deep.join("dup.txt"), "deep").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.search.text = "dup".into();
    app.apply_filter();
    app.settle_find();
    let hit = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "dup.txt")
        .map(|entry| entry.id.clone())
        .expect("the deep match is listed");
    app.select_id(&hit);
    app.duplicate_selection();

    // Open the hit's folder before the queued copy lands, and let its scan land there.
    app.navigate(deep.clone());
    app.settle_scan();
    assert!(
        !app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "dup copy.txt"),
        "the copy has not landed yet"
    );
    app.settle_paste();

    assert!(
        app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "dup copy.txt"),
        "the landing refreshed the hit's folder"
    );
    assert_eq!(
        app.listing.focused(),
        None,
        "the old search's selection was not installed here"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_transfer_does_not_install_its_error_over_an_archive() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    tree(&root, "tree", 200);
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let archive = root.join("pack.zip");
    {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        writer
            .start_file("inner.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"inside").unwrap();
        writer.finish().unwrap();
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.select_id("f:notes.md");
    app.duplicate_selection();
    std::fs::remove_file(root.join("notes.md")).unwrap();
    // An archive inside the origin folder opens while the transfer runs: the folder is
    // still `cwd`, but the view is the archive, not the folder.
    app.navigate_archive(archive, String::new());
    app.settle_paste();

    assert!(app.in_archive(), "still in the archive");
    assert_eq!(
        app.error, None,
        "the folder's failure did not land over the archive"
    );
    assert!(
        app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "inner.txt"),
        "the archive's own rows are still on screen"
    );
}

#[test]
fn a_cut_landing_keeps_a_copy_made_while_it_moved_on_the_system_clipboard() {
    use crate::tests::helpers::{action_key, paste_via_key, runtime};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(alpha.join("b.txt"), "bee").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.select_id("f:tree");
    action_key(&mut rt, Action::Cut, Key::Command('x'));
    rt.state.navigate(alpha.clone());
    rt.state.settle_scan();

    action_key(&mut rt, Action::Paste, Key::Command('v'));
    // Let the paste's clipboard reads accept the cut, without letting the frame land it.
    for _ in 0..50 {
        if rt.state.is_paste_pending() {
            break;
        }
        rt.frame(0.05);
    }
    assert!(rt.state.is_paste_pending(), "the cut is moving");
    // Copy B while the cut of the tree is still in flight.
    rt.state.select_id("f:b.txt");
    action_key(&mut rt, Action::Copy, Key::Command('c'));
    for _ in 0..20 {
        rt.frame(0.05);
    }
    rt.state.settle_paste();
    rt.state.settle_scan();

    assert_eq!(
        std::fs::read_dir(alpha.join("tree")).unwrap().count(),
        200,
        "the cut landed"
    );
    assert!(!root.join("tree").exists(), "the cut moved the tree");
    assert!(
        rt.state
            .clipboard
            .as_ref()
            .is_some_and(|held| !held.cut && held.paths == [alpha.join("b.txt")]),
        "the newer copy is the app's hold: {:?}",
        rt.state.clipboard
    );

    // The next paste uses B, not the spent cut rewritten over it.
    rt.state.navigate(root.clone());
    rt.state.settle_scan();
    paste_via_key(&mut rt);
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "bee",
        "the paste after the cut copied B"
    );
}
