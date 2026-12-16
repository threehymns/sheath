//! Wave-3 regression tests: copied-version removal, destination stamps, offer
//! tokens, and outstanding-scan banner protection.

use super::*;
use crate::keybinds::Action;
use crate::settings::Settings;
use rune::Tx;
use std::path::{Path, PathBuf};

use super::tests::tree;
#[cfg(all(unix, target_os = "linux"))]
use super::tests_wave2::different_devices;

#[cfg(all(unix, target_os = "linux"))]
#[test]
fn a_cross_volume_cut_does_not_remove_a_file_rewritten_after_copying() {
    let dir = tempfile::tempdir().unwrap();
    let dest_root = dir.path().join("dest");
    std::fs::create_dir(&dest_root).unwrap();
    let Ok(src_dir) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let tree = src_dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    std::fs::write(tree.join("file1.txt"), "v1-original").unwrap();
    if std::fs::write(tree.join("file2.bin"), vec![0u8; 16 << 20]).is_err() {
        return;
    }
    let dest_tree = dest_root.join("tree");
    if !different_devices(&tree, &dest_root) {
        return;
    }

    let writer_tree = tree.clone();
    let writer_dest = dest_tree.clone();
    let writer = std::thread::spawn(move || {
        for _ in 0..20_000_000 {
            if writer_dest.join("file2.bin").exists() {
                break;
            }
            std::hint::spin_loop();
        }
        // Rewrite the already-copied sibling in place (same entry, new bytes).
        std::fs::write(writer_tree.join("file1.txt"), "v2-modified").is_ok()
    });
    let result = crate::app::files::rename_or_copy_checked(&tree, &dest_tree, None, true);
    assert!(writer.join().unwrap(), "the rewrite landed during the copy");

    assert!(result.is_err(), "the move reports its incompleteness");
    assert_eq!(
        std::fs::read_to_string(tree.join("file1.txt")).unwrap(),
        "v2-modified",
        "the rewritten source was not removed"
    );
    assert!(
        dest_tree.join("file1.txt").exists(),
        "the completed destination copy stands"
    );
}

#[test]
fn a_queued_cut_refuses_a_replaced_destination_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(root.join("report.txt"), "report").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(vec![root.join("report.txt")], true),
    );
    // The chosen destination is renamed away and a new folder takes its path.
    let orig = root.join("alpha-orig");
    std::fs::rename(&alpha, &orig).unwrap();
    std::fs::create_dir(&alpha).unwrap();
    app.settle_paste();

    assert!(
        !alpha.join("report.txt").exists(),
        "nothing landed in the replacement folder"
    );
    assert!(
        !orig.join("report.txt").exists(),
        "and nothing landed in the renamed original either"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("report.txt")).unwrap(),
        "report",
        "the refused source remains"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("destination")),
        "the replaced destination is reported: {:?}",
        app.error
    );
}

#[test]
fn a_cut_of_a_replacement_made_before_paste_still_spends_the_held_cut() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    std::fs::write(root.join("report.txt"), "v1").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:report.txt");
    let mut tx = Tx::default();
    app.run_action(Action::Cut, &mut tx);
    // The file is replaced before Paste (no new cut): the paste accepts the
    // replacement, moves it, and spends the held cut that asked for the paste.
    std::fs::rename(root.join("report.txt"), root.join("gone.txt")).unwrap();
    std::fs::write(root.join("report.txt"), "replacement").unwrap();
    let held = app.clipboard.clone().expect("the cut is held");
    app.paster.request_paste(root.clone(), alpha.clone(), held);
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(alpha.join("report.txt")).unwrap(),
        "replacement",
        "the file present at paste moved"
    );
    assert!(
        app.clipboard.is_none(),
        "the held cut was spent by its own paste: {:?}",
        app.clipboard
    );
}

#[cfg(unix)]
#[test]
fn a_refused_drop_banner_survives_a_scan_already_outstanding() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    // A refresh is outstanding when the read-only folder refuses the drop: the
    // refusal must survive that scan landing, without being stored for replay.
    app.reload();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
    app.drop_files_into_cwd(&[root.join("notes.md")], &Tx::default());
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("writable")),
        "the refusal showed: {:?}",
        app.error
    );
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("writable")),
        "the outstanding scan did not overwrite the refusal: {:?}",
        app.error
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_archive_action_does_not_expire_the_folders_deferred_error() {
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
    app.navigate_archive(archive, String::new());
    app.settle_paste();
    assert_eq!(app.error, None, "the failure is deferred, not shown here");

    // An action inside the archive clears its own (empty) banner; the folder's
    // deferred error, sharing this cwd, must survive it.
    app.clear_error();
    app.navigate(root.clone());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("notes.md")),
        "the deferred error still shows in its folder: {:?}",
        app.error
    );
}
