use super::*;
use crate::settings::Settings;

#[test]
fn a_delete_sheet_submit_returns_before_the_removal_lands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    for i in 0..200 {
        std::fs::write(root.join(format!("file{i:03}.txt")), "x").unwrap();
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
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
        std::fs::read_dir(&root).unwrap().count(),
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
    std::fs::create_dir(&alpha).unwrap();
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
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

/// Lands one fabricated removal result through the remover's own slot, as a worker
/// landing between polls would: the active generation is the fabricated one, so the
/// landing is the fabricated removal's own.
fn land_a_finished_removal(
    app: &mut super::super::App,
    generation: u64,
    origin: PathBuf,
    error: Option<&str>,
) {
    app.remover.active = Some(generation);
    app.remover.active_sheet = None;
    let error = error.map(str::to_owned);
    app.remover.jobs.request((), move |()| Removed {
        generation,
        origin_cwd: origin,
        kind: RemoveKind::Delete,
        error,
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.remover.jobs.has_ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "the fabricated removal never landed"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(app.land_remove(), "the fabricated removal lands");
}

#[test]
fn a_failure_in_another_folder_is_shown_when_the_user_returns_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let beta = root.join("beta");
    std::fs::create_dir(&beta).unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.navigate(beta);
    app.settle_scan();

    // A removal from `root` fails while the user is in `beta`.
    land_a_finished_removal(&mut app, 71, root.clone(), Some("the removal failed"));

    app.navigate(root);
    app.settle_scan();
    assert_eq!(
        app.error.as_deref(),
        Some("the removal failed"),
        "returning to the origin folder shows its removal failure"
    );
}

#[test]
fn one_folders_failure_does_not_replace_anothers_and_success_does_not_clear_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let beta = root.join("beta");
    let gamma = root.join("gamma");
    std::fs::create_dir(&beta).unwrap();
    std::fs::create_dir(&gamma).unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.navigate(gamma);
    app.settle_scan();

    land_a_finished_removal(&mut app, 81, root.clone(), Some("fail from root"));
    land_a_finished_removal(&mut app, 82, beta.clone(), Some("fail from beta"));
    // A later success from the first folder must not retire its unshown failure.
    land_a_finished_removal(&mut app, 83, root.clone(), None);

    app.navigate(root.clone());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("fail from root")),
        "the root failure survived the beta failure and the later success: {:?}",
        app.error
    );

    app.navigate(beta);
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|e| e.contains("fail from beta")),
        "the beta failure is still owed to beta: {:?}",
        app.error
    );

    app.navigate(root);
    app.settle_scan();
    assert_eq!(app.error, None, "a failure retires once it has been shown");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failure_landing_inside_an_archive_open_in_the_origin_folder_is_not_shown_there() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let zip = root.join("bundle.zip");
    {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        writer
            .start_file("readme.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"hi").unwrap();
        writer.finish().unwrap();
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.archive = Some(super::super::archive::Archive::open(zip, String::new()).unwrap());

    land_a_finished_removal(
        &mut app,
        61,
        root.clone(),
        Some("couldn't delete the thing"),
    );

    assert!(
        app.sheet.is_none(),
        "no sheet reopened over the archive: {:?}",
        app.error
    );
    assert_eq!(
        app.error, None,
        "the origin folder's failure is not the archive's banner"
    );
}

#[test]
fn a_landed_result_is_not_reaped_as_empty_before_it_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("b.txt"), "b").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    // Batch A has landed in the slot but not been taken yet; batch B waits queued.
    app.remover.active = Some(41);
    app.remover.jobs.request((), |()| Removed {
        generation: 41,
        origin_cwd: root.clone(),
        kind: RemoveKind::Delete,
        error: None,
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.remover.jobs.has_ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "the fabricated removal never landed"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let items = app.removal_snapshot(&["f:b.txt".to_owned()]);
    app.remover
        .request(root.clone(), RemoveKind::Delete, items, None);
    assert_eq!(app.remover.queued.len(), 1, "batch B is queued behind A");

    assert!(
        !app.remover.reap_empty(),
        "a landed-but-untaken result is busy, not an empty slot"
    );
    assert!(
        app.remover.jobs.has_ready(),
        "batch A's result is still there to land"
    );
}

#[cfg(unix)]
#[test]
fn removal_snapshot_keeps_the_first_row_when_two_rows_share_an_id() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    // Two names differing only in invalid UTF-8 bytes lossy-decode to one name, so
    // both rows carry the same id.
    std::fs::write(root.join(OsStr::from_bytes(b"bad\xff")), "a").unwrap();
    std::fs::write(root.join(OsStr::from_bytes(b"bad\xfe")), "b").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    let rows = app.listing.rows();
    assert_eq!(rows.len(), 2, "both invalid-UTF-8 names list as rows");
    assert_eq!(rows[0].id, rows[1].id, "the lossy names share one row id");
    let id = rows[0].id.clone();
    let first = app
        .listing
        .find(&id)
        .expect("the shared id resolves to a row")
        .path
        .clone();

    let snapshot = app.removal_snapshot(&[id]);
    assert_eq!(snapshot.len(), 1);
    assert_eq!(
        snapshot[0].path, first,
        "the snapshot names the first row, as Listing::find does"
    );
}

#[cfg(unix)]
#[test]
fn queued_delete_refuses_a_replacement_at_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let slow = root.join("slow");
    std::fs::create_dir(&slow).unwrap();
    for i in 0..6_000 {
        std::fs::write(slow.join(format!("file{i:05}.txt")), "").unwrap();
    }
    let victim = root.join("victim");
    std::fs::create_dir(&victim).unwrap();
    std::fs::write(victim.join("inner.txt"), "original").unwrap();
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("marker.txt"), "replacement").unwrap();

    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.select_id("f:slow");
    app.begin_delete();
    app.submit_sheet(&mut rune::Tx::default());
    app.select_id("f:victim");
    app.begin_delete();
    app.submit_sheet(&mut rune::Tx::default());
    // The victim's delete is queued behind the slow batch: the user renames it
    // away and moves a replacement into its path.
    let moved = root.join("victim_moved");
    std::fs::rename(&victim, &moved).unwrap();
    std::fs::rename(&other, &victim).unwrap();

    app.settle_remove();
    app.settle_scan();

    assert!(!slow.exists(), "the slow batch removed its folder");
    assert!(
        victim.join("marker.txt").exists(),
        "the replacement at the queued path survived"
    );
    assert!(
        moved.join("inner.txt").exists(),
        "the renamed original is where the user put it"
    );
    let shown = app
        .sheet
        .as_ref()
        .and_then(|sheet| sheet.error.clone())
        .or_else(|| app.error.clone())
        .unwrap_or_default();
    assert!(
        shown.contains("victim"),
        "the refusal is reported for the victim: {shown:?}"
    );
}

#[test]
fn closing_the_window_runs_the_removals_it_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let slow = root.join("slow");
    std::fs::create_dir(&slow).unwrap();
    for i in 0..6_000 {
        std::fs::write(slow.join(format!("file{i:05}.txt")), "").unwrap();
    }
    let queued = root.join("queued");
    std::fs::create_dir(&queued).unwrap();
    std::fs::write(queued.join("keep.txt"), "x").unwrap();

    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.select_id("f:slow");
    app.begin_delete();
    app.submit_sheet(&mut rune::Tx::default());
    app.select_id("f:queued");
    app.begin_delete();
    app.submit_sheet(&mut rune::Tx::default());

    super::super::on_close(&mut app, &mut rune::Tx::default());

    assert!(!slow.exists(), "the active removal finished");
    assert!(
        !queued.exists(),
        "the queued removal ran before the close completed"
    );
    assert!(!app.is_remove_pending(), "nothing is left pending");
}
