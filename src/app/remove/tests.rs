use super::*;
use crate::settings::Settings;
use std::fs;
use std::path::Path;

fn open_app(root: &Path) -> super::super::App {
    let mut app = super::super::App::open_with(root.to_path_buf(), Settings::default());
    app.store = crate::config::Store::none();
    app.reload();
    app.settle_scan();
    app
}

fn settle_folder(app: &mut super::super::App) {
    app.settle_scan();
    app.land_remove();
}

#[test]
fn a_delete_sheet_submit_returns_before_the_removal_lands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    for i in 0..200 {
        fs::write(root.join(format!("file{i:03}.txt")), "x").unwrap();
    }
    let mut app = open_app(&root);
    app.listing.select_all();
    app.begin_delete();
    assert_eq!(
        app.sheet.as_ref().map(|s| s.kind),
        Some(SheetKind::Delete),
        "the delete sheet opens for the selection"
    );

    app.submit_sheet(&mut rune::Tx::default());

    assert!(app.sheet.is_none(), "the sheet closes at submit");
    assert!(
        app.is_remove_pending(),
        "the removal is the worker's, not the submit's"
    );
    assert_eq!(
        app.listing.folder_len(),
        200,
        "no landed reload has replaced the listing yet"
    );

    app.settle_remove();
    app.settle_scan();
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "the worker removed every file"
    );
    assert!(app.error.is_none(), "no error: {:?}", app.error);
    assert!(app.sheet.is_none(), "success reopened nothing");
}

#[test]
fn a_removal_landing_after_navigation_does_not_install_the_old_folders_landing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    fs::create_dir(&alpha).unwrap();
    fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = open_app(&root);
    app.select_id("f:notes.md");

    app.begin_delete();
    app.submit_sheet(&mut rune::Tx::default());
    // Leave the folder the removal started in before its worker lands.
    app.navigate(alpha.clone());
    app.settle_remove();
    app.settle_scan();

    assert!(
        !root.join("notes.md").exists(),
        "the removal landed beside its target anyway"
    );
    assert_eq!(app.cwd, alpha, "still in the folder navigated to");
    assert_eq!(app.error, None, "no banner owed by the folder left behind");
    assert!(
        app.sheet.is_none(),
        "no sheet owed by the folder left behind reopened here"
    );
}

#[test]
fn reap_empty_keeps_a_landed_but_untaken_result_until_land_remove_takes_it() {
    let mut remover = Remover::default();
    let sheet = Sheet {
        kind: SheetKind::Delete,
        targets: vec!["f:first.txt".into()],
        name: "first.txt".into(),
        edit: rune::TextEdit::new(""),
        error: None,
    };
    remover.request(
        PathBuf::from("/a"),
        RemoveKind::Delete,
        Vec::new(),
        Some(sheet),
    );
    remover.request(PathBuf::from("/b"), RemoveKind::Delete, Vec::new(), None);
    let first_gen = remover.active.expect("first job is active");

    // Wait until the first worker has published its answer in `Latest` without calling `take()`.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while remover.jobs.is_pending() {
        assert!(
            std::time::Instant::now() < deadline,
            "first job never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(remover.jobs.has_ready(), "answer is landed but untaken");

    assert!(
        !remover.reap_empty(),
        "reap_empty must not treat an untaken result as an empty slot"
    );
    assert_eq!(remover.active, Some(first_gen));
    assert!(
        remover.active_sheet.is_some(),
        "active sheet stays intact for the untaken answer"
    );
    assert_eq!(remover.queued.len(), 1, "queued job has not replaced it");

    let (finished, returned_sheet) = remover.take().expect("untaken result survives");
    assert_eq!(finished.generation, first_gen);
    assert_eq!(
        returned_sheet.as_ref().map(|s| s.name.as_str()),
        Some("first.txt")
    );
}

#[cfg(unix)]
#[test]
fn removal_snapshot_keeps_the_first_row_when_two_rows_share_a_lossy_id() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let first_name = OsString::from_vec(vec![b'a', 0x80, b'.', b't', b'x', b't']);
    let second_name = OsString::from_vec(vec![b'a', 0x81, b'.', b't', b'x', b't']);
    let first_path = root.join(&first_name);
    let second_path = root.join(&second_name);
    fs::write(&first_path, "first").unwrap();
    fs::write(&second_path, "second").unwrap();

    let app = open_app(&root);
    let rows: Vec<_> = app.listing.rows().iter().collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].id, rows[1].id,
        "lossy UTF-8 names produce the same row id"
    );
    let expected_path = rows[0].path.clone();
    let shared_id = rows[0].id.clone();

    let snapshot = app.removal_snapshot(&[shared_id]);
    assert_eq!(snapshot.len(), 1);
    assert_eq!(
        snapshot[0].path, expected_path,
        "removal_snapshot keeps the first matching row, matching Listing::find"
    );
}

#[cfg(unix)]
#[test]
fn queued_delete_refuses_to_remove_a_replacement_at_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("folder");
    let moved = root.join("folder-moved");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("old.txt"), "old").unwrap();

    let job = Job {
        generation: 1,
        origin_cwd: root.clone(),
        kind: RemoveKind::Delete,
        items: vec![RemoveItem {
            path: target.clone(),
            name: "folder".into(),
            is_dir: true,
            identity: file_identity(&target),
        }],
    };

    // Rename the queued folder away and put a different folder at its old path.
    fs::rename(&target, &moved).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(target.join("new.txt"), "new").unwrap();

    let removed = run(job);
    let err = removed.error.expect("replacement must be refused");
    assert!(err.contains("replaced"), "unexpected error: {err}");
    assert!(
        target.join("new.txt").exists(),
        "replacement folder was not deleted"
    );
    assert!(
        moved.join("old.txt").exists(),
        "renamed original was untouched"
    );
}

#[cfg(unix)]
#[test]
fn queued_trash_refuses_to_remove_a_replacement_at_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("item.txt");
    let moved = root.join("item-moved.txt");
    fs::write(&target, "old").unwrap();

    let job = Job {
        generation: 1,
        origin_cwd: root.clone(),
        kind: RemoveKind::Trash,
        items: vec![RemoveItem {
            path: target.clone(),
            name: "item.txt".into(),
            is_dir: false,
            identity: file_identity(&target),
        }],
    };

    fs::rename(&target, &moved).unwrap();
    fs::write(&target, "new").unwrap();

    let removed = run(job);
    let err = removed.error.expect("replacement must be refused");
    assert!(err.contains("replaced"), "unexpected error: {err}");
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "new",
        "replacement file was not trashed"
    );
    assert_eq!(
        fs::read_to_string(&moved).unwrap(),
        "old",
        "renamed original was untouched"
    );
}

#[cfg(unix)]
#[test]
fn queued_delete_direct_refuses_to_remove_a_replacement_at_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("swap.txt");
    let moved = root.join("swap-moved.txt");
    let blocker = root.join("blocker.txt");
    fs::write(&target, "old").unwrap();
    fs::write(&blocker, "block").unwrap();

    let mut app = open_app(&root);
    app.config.confirm_delete = false;
    // Queue a replacement-protected Delete directly behind a slow active job.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    app.remover.active = Some(1);
    app.remover.generation = 1;
    app.remover.jobs.request((), move |()| {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
        Removed {
            generation: 1,
            origin_cwd: root.clone(),
            kind: RemoveKind::Delete,
            error: None,
        }
    });

    app.select_id("f:swap.txt");
    app.begin_delete();
    assert_eq!(app.remover.queued.len(), 1, "direct delete waits in queue");

    fs::rename(&target, &moved).unwrap();
    fs::write(&target, "new").unwrap();

    tx.send(()).unwrap();
    app.settle_remove();
    settle_folder(&mut app);

    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "new",
        "replacement survived direct delete"
    );
    assert!(
        app.error.as_deref().is_some_and(|e| e.contains("replaced")),
        "expected replacement error, got {:?}",
        app.error
    );
}

#[cfg(unix)]
#[test]
fn queued_delete_refuses_to_remove_a_new_file_created_at_a_missing_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let target = root.join("appeared.txt");

    let job = Job {
        generation: 1,
        origin_cwd: root.clone(),
        kind: RemoveKind::Delete,
        items: vec![RemoveItem {
            path: target.clone(),
            name: "appeared.txt".into(),
            is_dir: false,
            identity: file_identity(&target),
        }],
    };
    assert!(job.items[0].identity.is_none());

    fs::write(&target, "new").unwrap();
    let removed = run(job);
    let err = removed.error.expect("newly created file must be refused");
    assert!(err.contains("replaced"), "unexpected error: {err}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_removal_failure_does_not_reload_or_reopen_over_an_archive_in_the_origin_folder() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let archive_path = root.join("pack.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
    writer
        .start_file("inside.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"hello").unwrap();
    writer.finish().unwrap();
    let mut app = open_app(&root);
    let missing = root.join("missing.txt");
    app.remover.request(
        root.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: missing.clone(),
            name: "missing.txt".into(),
            is_dir: false,
            identity: None,
        }],
        Some(Sheet {
            kind: SheetKind::Delete,
            targets: vec!["f:missing.txt".into()],
            name: "missing.txt".into(),
            edit: rune::TextEdit::new(""),
            error: None,
        }),
    );

    // Open the archive inside `root`: `app.cwd` stays equal to `root`, while `app.location()`
    // is `Location::Archive`.
    app.navigate_archive(archive_path, String::new());
    assert_eq!(app.cwd, root);
    assert!(app.in_archive());

    app.settle_remove();
    assert!(
        app.sheet.is_none(),
        "origin folder's delete sheet must not reopen over the open archive"
    );
    assert!(
        app.error.is_none(),
        "origin folder's failure banner must not appear over the open archive"
    );

    // Leaving the archive returns to `Location::Folder(root)` and displays the failure.
    app.up();
    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("Couldn’t delete “missing.txt”")),
        "expected failure after leaving archive, got {:?}",
        app.error
    );
}

#[test]
fn an_off_origin_removal_failure_survives_navigation_back_to_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    fs::create_dir(&alpha).unwrap();
    fs::create_dir(&beta).unwrap();

    let mut app = open_app(&alpha);
    app.remover.request(
        alpha.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: alpha.join("missing.txt"),
            name: "missing.txt".into(),
            is_dir: false,
            identity: None,
        }],
        None,
    );
    app.navigate(beta.clone());
    app.settle_remove();
    settle_folder(&mut app);

    assert_eq!(app.cwd, beta);
    assert_eq!(app.error, None, "failure must not show in beta");

    // Return to alpha: `show()` clears `deferred_error`, but Remover keeps the failure.
    app.navigate(alpha);
    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("Couldn’t delete “missing.txt”")),
        "failure must be shown after returning to alpha, got {:?}",
        app.error
    );
}

#[test]
fn another_folders_removal_failure_does_not_overwrite_an_earlier_unreported_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    let gamma = root.join("gamma");
    fs::create_dir(&alpha).unwrap();
    fs::create_dir(&beta).unwrap();
    fs::create_dir(&gamma).unwrap();

    let mut app = open_app(&gamma);
    for (folder, name) in [(&alpha, "alpha-missing.txt"), (&beta, "beta-missing.txt")] {
        app.remover.request(
            folder.clone(),
            RemoveKind::Delete,
            vec![RemoveItem {
                path: folder.join(name),
                name: name.into(),
                is_dir: false,
                identity: None,
            }],
            None,
        );
        app.settle_remove();
    }
    assert_eq!(app.error, None, "still in gamma");

    app.navigate(alpha);
    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("alpha-missing.txt")),
        "alpha failure was preserved: {:?}",
        app.error
    );

    app.navigate(beta);
    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("beta-missing.txt")),
        "beta failure was preserved: {:?}",
        app.error
    );
}

#[test]
fn a_successful_removal_from_the_origin_folder_does_not_discard_an_unreported_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    fs::create_dir(&alpha).unwrap();
    fs::create_dir(&beta).unwrap();
    let ok_file = alpha.join("ok.txt");
    fs::write(&ok_file, "ok").unwrap();

    let mut app = open_app(&beta);
    app.remover.request(
        alpha.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: alpha.join("missing.txt"),
            name: "missing.txt".into(),
            is_dir: false,
            identity: None,
        }],
        None,
    );
    app.settle_remove();

    app.remover.request(
        alpha.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: ok_file.clone(),
            name: "ok.txt".into(),
            is_dir: false,
            identity: file_identity(&ok_file),
        }],
        None,
    );
    app.settle_remove();
    assert!(!ok_file.exists());

    app.navigate(alpha);
    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("missing.txt")),
        "earlier unreported failure survived the later success: {:?}",
        app.error
    );
}

#[test]
fn a_same_folder_success_does_not_clear_an_unreported_failure_before_its_reload() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let ok_file = root.join("ok.txt");
    fs::write(&ok_file, "ok").unwrap();

    let mut app = open_app(&root);
    app.remover.request(
        root.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: root.join("missing.txt"),
            name: "missing.txt".into(),
            is_dir: false,
            identity: None,
        }],
        None,
    );
    app.settle_remove();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("missing.txt")),
        "direct failure shows immediately: {:?}",
        app.error
    );

    // Before the reload scan finishes, another batch succeeds in the same folder.
    app.remover.request(
        root.clone(),
        RemoveKind::Delete,
        vec![RemoveItem {
            path: ok_file.clone(),
            name: "ok.txt".into(),
            is_dir: false,
            identity: file_identity(&ok_file),
        }],
        None,
    );
    app.settle_remove();
    assert!(!ok_file.exists());
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("missing.txt")),
        "success must not clear the unreported failure: {:?}",
        app.error
    );

    settle_folder(&mut app);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("missing.txt")),
        "failure survives the reload scan too: {:?}",
        app.error
    );
}
