//! Regression tests for the parked-archive reuse in PR #139's review: a
//! replacement that preserves size+mtime, an explicit Refresh, and a corrupt
//! archive reached by same-file navigation (child folder, Back/Forward).

use super::helpers::*;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tempfile::TempDir;

fn zip_with(dir: &TempDir, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.path().join(name);
    let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (inner, body) in files {
        writer
            .start_file(*inner, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap();
    path
}

fn set_modified(path: &std::path::Path, when: std::time::SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(when))
        .unwrap();
}

#[test]
fn refreshing_an_archive_rereads_a_same_size_same_mtime_replacement() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("folder/a.txt", b"same-size\n")]);
    let (size, modified) = {
        let metadata = fs::metadata(&archive).unwrap();
        (metadata.len(), metadata.modified().unwrap())
    };
    let mut app = app(&dir);
    app.open_archive(archive.clone());
    app.open_id("f:folder");
    assert_eq!(names(&app), ["a.txt"]);

    // The replacement differs only in the member's name: same total size, and
    // its mtime is put back to the original's, so size+mtime alone cannot
    // tell the two archives apart. An explicit Refresh must still re-read.
    zip_with(&dir, "bundle.zip", &[("folder/b.txt", b"same-size\n")]);
    assert_eq!(fs::metadata(&archive).unwrap().len(), size);
    set_modified(&archive, modified);
    app.refresh();
    assert_eq!(names(&app), ["b.txt"]);
}

#[test]
fn opening_a_folder_of_a_corrupted_archive_keeps_the_current_folder_and_forward() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("folder/a.txt", b"a\n")]);
    let mut app = app(&dir);
    app.open_archive(archive.clone());
    app.open_id("f:folder");
    app.back();
    assert_eq!(names(&app), ["folder"]);
    assert!(app.can_forward(), "the folder step is a Forward step now");

    // The archive becomes unreadable while its root is open; opening the child
    // must fail like a fresh open would: error shown, still at the root, and
    // the Forward step not truncated by a destination that never opened.
    fs::write(&archive, b"not a zip at all anymore").unwrap();
    app.open_id("f:folder");
    let Some(error) = &app.error else {
        panic!("the failure is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
    assert_eq!(names(&app), ["folder"], "the window stays at the root");
    assert!(app.can_forward(), "the forward step survives the failure");
}

#[test]
fn back_to_the_root_of_a_corrupted_archive_is_rejected() {
    let dir = fixture();
    let archive = zip_with(&dir, "bundle.zip", &[("folder/a.txt", b"a\n")]);
    let mut app = app(&dir);
    app.open_archive(archive.clone());
    app.open_id("f:folder");
    assert_eq!(names(&app), ["a.txt"]);

    // The archive becomes unreadable with its child folder open; Back to the
    // root must be rejected before the view resets, leaving the child folder
    // on screen with the error, exactly as a failed open leaves its folder.
    fs::write(&archive, b"not a zip at all anymore").unwrap();
    app.back();
    let Some(error) = &app.error else {
        panic!("the failure is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
    assert!(app.in_archive(), "still in the archive it was in");
    assert_eq!(names(&app), ["a.txt"], "the view was not reset to the root");
}

#[test]
fn an_archive_corrupted_during_its_open_leaves_the_location_forward_and_parked_archive() {
    let dir = fixture();
    let parked = zip_with(&dir, "parked.zip", &[("folder/a.txt", b"a\n")]);
    // A large second archive, so its parse runs long enough for a corrupt
    // replacement to land while it is being read: the parse still finishes
    // from the handle it opened, and only a freshness check made after that
    // parse sees the file the path names now.
    let incoming = {
        let path = dir.path().join("incoming.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for index in 0..60_000 {
            writer
                .start_file(format!("folder/f{index:05}.txt"), options)
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
        path
    };
    let corrupt = dir.path().join("corrupt.zip");
    fs::write(&corrupt, b"not a zip at all anymore").unwrap();

    let mut app = app(&dir);
    app.open_archive(parked.clone());
    app.open_id("f:folder");
    app.back();
    assert_eq!(names(&app), ["folder"]);
    assert!(app.can_forward(), "the folder step is a Forward step now");
    let parked_label = app.location_label();

    let swap = incoming.clone();
    let swap_in = corrupt.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let _ = fs::remove_file(&swap);
        let _ = fs::rename(&swap_in, &swap);
    });
    app.open_archive(incoming);

    let Some(error) = &app.error else {
        panic!("the corruption landing during the open is reported")
    };
    assert!(error.contains("Couldn’t open"), "{error}");
    assert_eq!(
        app.location_label(),
        parked_label,
        "a failed open leaves the window where it was"
    );
    assert_eq!(
        names(&app),
        ["folder"],
        "the rows still show the parked archive"
    );
    assert!(
        app.can_forward(),
        "the Forward step survives a destination that never opened"
    );

    // The parked archive was neither replaced nor retargeted by the failure:
    // its Forward step still walks into it.
    app.forward();
    assert_eq!(names(&app), ["a.txt"], "the parked archive still answers");
}
