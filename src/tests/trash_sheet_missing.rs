//! A trash or delete sheet whose batch a reload changes under it: one target is
//! renamed on disk while the sheet is open, the watcher reload lands without it,
//! and Confirm must say so and show the remaining targets for review instead of
//! silently acting on the subset that still resolves.

use super::helpers::*;
use crate::app::{App, SheetKind};
use rune::Tx;
use std::fs;

fn select_pair(app: &mut App) {
    app.select_id("f:file2.txt");
    app.listing.toggle("f:file10.txt");
    app.sync_focus();
    assert_eq!(app.selection_len(), 2, "the pair is chosen");
}

#[test]
fn a_delete_sheet_whose_target_vanishes_on_reload_reviews_the_rest_before_deleting() {
    let dir = fixture();
    let mut app = app(&dir);
    app.config.confirm_delete = true;
    select_pair(&mut app);
    app.begin_delete();

    let sheet = app.sheet.as_ref().expect("the delete sheet opens");
    assert_eq!(sheet.kind, SheetKind::Delete);
    assert_eq!(sheet.targets.len(), 2);
    let opened_names = sheet.names.clone();
    assert!(
        opened_names.contains("file2.txt") && opened_names.contains("file10.txt"),
        "the opening snapshot lists both: {opened_names:?}"
    );

    // file2.txt is renamed outside the app and the reload lands without its row.
    fs::rename(dir.path().join("file2.txt"), dir.path().join("renamed.txt")).unwrap();
    app.reload();
    app.settle_scan();
    assert!(!names(&app).contains(&"file2.txt"), "the row is gone");
    assert!(
        names(&app).contains(&"renamed.txt"),
        "its new name is listed"
    );

    // The sheet keeps the opening snapshot, targets included, until reviewed.
    let sheet = app.sheet.as_ref().expect("the sheet stays open");
    assert_eq!(sheet.targets.len(), 2, "the original batch is still shown");
    assert_eq!(sheet.names, opened_names, "the snapshot is not rewritten");

    // The first Confirm deletes nothing: it narrows the sheet to what remains.
    app.submit_sheet(&mut Tx::default());
    let sheet = app.sheet.as_ref().expect("review keeps the sheet open");
    assert_eq!(
        sheet.targets,
        ["f:file10.txt"],
        "only the surviving target remains"
    );
    assert_eq!(sheet.name, "file10.txt", "the heading names what is left");
    assert_eq!(sheet.names, "", "a single remaining item lists no names");
    let error = sheet.error.as_deref().expect("the review is explained");
    assert!(
        error.contains("no longer") && error.contains("Review the remaining"),
        "the user is told one item went and to review the rest: {error}"
    );
    assert!(
        dir.path().join("file10.txt").exists(),
        "nothing was deleted on the stale confirmation"
    );
    assert!(
        dir.path().join("renamed.txt").exists(),
        "the rename is untouched"
    );

    // The second Confirm, on the reviewed sheet, deletes the remaining item.
    app.submit_sheet(&mut Tx::default());
    app.settle_scan();
    assert!(app.sheet.is_none(), "the sheet closes");
    assert!(
        !dir.path().join("file10.txt").exists(),
        "the reviewed item was deleted"
    );
    assert!(dir.path().join("renamed.txt").exists());
}

#[test]
fn a_trash_sheet_whose_target_vanishes_on_reload_reviews_the_rest_before_trashing() {
    let dir = fixture();
    let mut app = app(&dir);
    app.config.confirm_trash = true;
    select_pair(&mut app);
    app.begin_trash();

    let sheet = app.sheet.as_ref().expect("the trash sheet opens");
    assert_eq!(sheet.kind, SheetKind::Trash);
    assert_eq!(sheet.targets.len(), 2);

    // The other target vanishes this time, so the survivor is file2.txt.
    fs::rename(dir.path().join("file10.txt"), dir.path().join("moved.txt")).unwrap();
    app.reload();
    app.settle_scan();
    assert!(!names(&app).contains(&"file10.txt"), "the row is gone");

    app.submit_sheet(&mut Tx::default());
    let sheet = app.sheet.as_ref().expect("review keeps the sheet open");
    assert_eq!(sheet.targets, ["f:file2.txt"], "only file2.txt remains");
    assert_eq!(sheet.name, "file2.txt");
    assert!(
        sheet
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Review the remaining")),
        "the review is required: {:?}",
        sheet.error
    );
    assert!(
        dir.path().join("file2.txt").exists(),
        "nothing was trashed on the stale confirmation"
    );

    app.submit_sheet(&mut Tx::default());
    app.settle_scan();
    assert!(app.sheet.is_none(), "the sheet closes");
    assert!(
        !dir.path().join("file2.txt").exists(),
        "the reviewed item was trashed"
    );
    assert!(
        dir.path().join("moved.txt").exists(),
        "the rename is untouched"
    );
}

#[test]
fn an_unchanged_delete_batch_still_confirms_on_the_first_submit() {
    let dir = fixture();
    let mut app = app(&dir);
    app.config.confirm_delete = true;
    select_pair(&mut app);
    app.begin_delete();
    assert_eq!(
        app.sheet.as_ref().map(|sheet| sheet.targets.len()),
        Some(2),
        "the sheet opens for the pair"
    );

    app.submit_sheet(&mut Tx::default());
    app.settle_scan();

    assert!(app.sheet.is_none(), "unchanged batches keep the fast path");
    assert!(!dir.path().join("file2.txt").exists(), "both were deleted");
    assert!(!dir.path().join("file10.txt").exists(), "both were deleted");
}
