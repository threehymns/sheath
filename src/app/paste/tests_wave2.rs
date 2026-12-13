//! Wave-2 regression tests for the queued-transfer races CodeRabbit found in the
//! landed guards: stale parents, missing sources, cross-volume removals, cut
//! supersede, search-selection binding, and deferred-error lifetimes.

use super::*;
use crate::keybinds::Action;
use crate::settings::Settings;
use rune::Tx;
use std::path::{Path, PathBuf};

use super::tests::tree;

#[cfg(all(unix, target_os = "linux"))]
pub(super) fn different_devices(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() != b.dev(),
        _ => false,
    }
}

#[test]
fn a_source_missing_at_acceptance_stays_refused_if_it_appears_while_queued() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    // The cut names a file that does not exist yet when the request is accepted.
    let late = root.join("late.txt");
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(vec![late.clone()], true),
    );
    std::fs::write(&late, "late").unwrap();
    app.settle_paste();

    assert!(
        !alpha.join("late.txt").exists(),
        "a file that appeared after acceptance was not moved"
    );
    assert_eq!(std::fs::read_to_string(&late).unwrap(), "late");
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("changed")),
        "the missing source is reported: {:?}",
        app.error
    );
}

#[test]
fn a_stale_parent_does_not_suppress_its_fresh_selected_child() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    let parent = root.join("parent");
    std::fs::create_dir(&parent).unwrap();
    std::fs::write(parent.join("child.txt"), "child").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:tree");
    app.duplicate_selection();
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(vec![parent.clone(), parent.join("child.txt")], false),
    );
    // The parent the press chose is renamed away and replaced by a new folder; the
    // original child (same entry, fresh stamp) is moved back under the replacement.
    let orig = root.join("porig");
    std::fs::rename(&parent, &orig).unwrap();
    std::fs::create_dir(&parent).unwrap();
    std::fs::rename(orig.join("child.txt"), parent.join("child.txt")).unwrap();
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(alpha.join("child.txt")).unwrap(),
        "child",
        "the fresh child landed on its own"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("changed")),
        "the stale parent is reported even though the child landed: {:?}",
        app.error
    );
}

#[test]
fn a_stale_source_is_reported_even_when_other_cut_items_move() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    tree(&root, "tree", 200);
    std::fs::write(root.join("a.txt"), "a-chosen").unwrap();
    std::fs::write(root.join("b.txt"), "b-chosen").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    let paths = vec![root.join("a.txt"), root.join("b.txt")];
    app.clipboard = Some(crate::app::Clipboard::new(paths.clone(), true));

    app.select_id("f:tree");
    app.duplicate_selection();
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(paths, true),
    );
    std::fs::rename(root.join("a.txt"), root.join("a-moved.txt")).unwrap();
    std::fs::write(root.join("a.txt"), "a-replacement").unwrap();
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(alpha.join("b.txt")).unwrap(),
        "b-chosen",
        "the fresh item moved"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("changed")),
        "the stale item is reported despite the landing: {:?}",
        app.error
    );
    assert!(
        app.clipboard.as_ref().is_some_and(|held| held.cut),
        "an incomplete cut is not spent as a clean one"
    );
}

#[test]
fn a_same_paths_cut_made_again_survives_the_first_cuts_landing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    std::fs::write(root.join("report.txt"), "orig").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.select_id("f:report.txt");
    let mut tx = Tx::default();
    app.run_action(Action::Cut, &mut tx);
    app.paster.request_paste(
        root.clone(),
        alpha.clone(),
        crate::app::Clipboard::new(vec![root.join("report.txt")], true),
    );
    // Wait (bounded) for the first cut's worker to finish moving the original,
    // without landing it: the answer sits untaken in the slot while a different
    // file takes the path and is cut. Only then does the first landing run.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.paster.jobs.has_ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "the first cut never landed on the worker"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    std::fs::write(root.join("report.txt"), "new").unwrap();
    app.select_id("f:report.txt");
    app.run_action(Action::Cut, &mut tx);
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(alpha.join("report.txt")).unwrap(),
        "orig",
        "the first cut landed"
    );
    assert!(
        app.clipboard
            .as_ref()
            .is_some_and(|held| held.cut && held.paths == [root.join("report.txt")]),
        "the newer same-paths cut was not spent by the first landing: {:?}",
        app.clipboard
    );
}

#[test]
fn a_duplicate_search_selection_is_not_installed_after_the_query_clears() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let deep = root.join("deep");
    std::fs::create_dir(&deep).unwrap();
    std::fs::create_dir(root.join("alpha")).unwrap();
    // The hit is a folder of 200 files: its copy takes long enough that clearing
    // the query right after the press provably precedes the landing, with no
    // blocker transfer whose own landing would install a selection of its own.
    tree(&deep, "tree2", 200);
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    app.search.text = "tree2".into();
    app.apply_filter();
    app.settle_find();
    let hit = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .find(|entry| entry.name == "tree2")
        .map(|entry| entry.id.clone())
        .expect("the deep match is listed");
    app.select_id(&hit);
    app.duplicate_selection();

    // Clear the query and choose a plain folder row before the copy lands.
    app.search.text.clear();
    app.apply_filter();
    app.select_id("f:alpha");
    app.settle_paste();
    app.settle_scan();

    assert_eq!(
        std::fs::read_dir(deep.join("tree2 copy")).unwrap().count(),
        200,
        "the copy landed beside the hit"
    );
    assert_eq!(
        app.listing.focused(),
        Some("f:alpha"),
        "the row chosen after the query cleared kept the selection"
    );
}

#[cfg(unix)]
#[test]
fn a_refused_drop_error_is_not_replayed_on_the_next_visit() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let alpha = root.join("alpha");
    std::fs::create_dir(&alpha).unwrap();
    std::fs::write(root.join("notes.md"), "notes").unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();

    // A read-only folder refuses the drop outright: the banner shows, nothing reloads.
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
    app.drop_files_into_cwd(&[root.join("notes.md")], &Tx::default());
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(app.error.is_some(), "the refusal showed: {:?}", app.error);

    app.navigate(alpha.clone());
    app.settle_scan();
    app.navigate(root.clone());
    app.settle_scan();
    assert_eq!(
        app.error, None,
        "the shown refusal was not replayed on return"
    );
}

#[cfg(all(unix, target_os = "linux"))]
#[test]
fn a_cut_refuses_a_destination_that_appears_while_the_batch_moves() {
    // The first item crosses volumes, so its copy takes long enough to synchronize
    // on: the occupant for the last item is created while that copy is still
    // running, provably before the last item's move.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let dest = root.join("dest");
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(root.join("small.txt"), "small").unwrap();
    let Ok(big_dir) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let big = big_dir.path().join("big.bin");
    // A mount too small for the fixture skips the test instead of failing setup.
    if std::fs::write(&big, vec![0u8; 16 << 20]).is_err() {
        return;
    }
    if !different_devices(&big, &dest) {
        return;
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.paster.request_paste(
        root.clone(),
        dest.clone(),
        crate::app::Clipboard::new(vec![big, root.join("small.txt")], true),
    );

    let occupant = dest.join("small.txt");
    for _ in 0..10_000_000 {
        if dest.join("big.bin").exists() {
            break;
        }
        std::hint::spin_loop();
    }
    std::fs::write(&occupant, "occupant").unwrap();
    app.settle_paste();

    assert_eq!(
        std::fs::read_to_string(&occupant).unwrap(),
        "occupant",
        "the file that took the destination name was not replaced by the cut"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("small.txt")).unwrap(),
        "small",
        "the refused source remains"
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Couldn’t move")),
        "the refusal is reported: {:?}",
        app.error
    );
}

#[cfg(all(unix, target_os = "linux"))]
#[test]
fn a_cross_volume_cut_does_not_remove_contents_the_copy_never_saw() {
    let dir = tempfile::tempdir().unwrap();
    let dest_root = dir.path().join("dest");
    std::fs::create_dir(&dest_root).unwrap();
    let Ok(src_dir) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let tree = src_dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    if std::fs::write(tree.join("file1.bin"), vec![0u8; 16 << 20]).is_err() {
        return;
    }
    let dest_tree = dest_root.join("tree");
    if !different_devices(&tree, &dest_root) {
        return;
    }

    let writer_tree = tree.clone();
    let writer_dest = dest_tree.clone();
    let writer = std::thread::spawn(move || {
        // Spin (no sleep) so the write provably lands during the copy, which
        // started when the destination file appeared; report whether it did.
        for _ in 0..20_000_000 {
            if writer_dest.join("file1.bin").exists() {
                break;
            }
            std::hint::spin_loop();
        }
        std::fs::write(writer_tree.join("new.txt"), "new").is_ok()
    });
    let result = crate::app::files::rename_or_copy_checked(&tree, &dest_tree, None, true);
    assert!(writer.join().unwrap(), "the new source file landed during the copy");

    assert!(result.is_err(), "the move reports its incompleteness");
    assert_eq!(
        std::fs::metadata(dest_tree.join("file1.bin"))
            .unwrap()
            .len(),
        16 << 20,
        "the completed destination copy stands"
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("new.txt")).unwrap(),
        "new",
        "the file the copy never saw was not removed"
    );
    assert!(
        !dest_tree.join("new.txt").exists(),
        "and it was never part of the copy"
    );
}

#[cfg(all(unix, target_os = "linux"))]
#[test]
fn a_move_that_copies_but_cannot_remove_refreshes_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let dest = root.join("dest");
    std::fs::create_dir(&dest).unwrap();
    let Ok(src_dir) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let sub = src_dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    if std::fs::write(sub.join("item.bin"), vec![0u8; 16 << 20]).is_err() {
        return;
    }
    if !different_devices(&sub, &dest) {
        return;
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.navigate(dest.clone());
    app.settle_scan();
    assert!(
        !app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "sub"),
        "the destination starts without the folder"
    );
    app.paster.request_paste(
        src_dir.path().to_path_buf(),
        dest.clone(),
        crate::app::Clipboard::new(vec![sub.clone()], true),
    );
    // A new file appears in the source folder while it copies, so the source
    // removal refuses (not empty) after the destination copy has landed: the
    // move fails, but the destination folder changed and must refresh.
    let writer_sub = sub.clone();
    let writer_dest = dest.join("sub");
    let writer = std::thread::spawn(move || {
        for _ in 0..20_000_000 {
            if writer_dest.join("item.bin").exists() {
                break;
            }
            std::hint::spin_loop();
        }
        std::fs::write(writer_sub.join("new.txt"), "new").is_ok()
    });
    app.settle_paste();
    assert!(writer.join().unwrap(), "the new source file landed during the copy");

    assert_eq!(
        std::fs::metadata(dest.join("sub").join("item.bin"))
            .unwrap()
            .len(),
        16 << 20,
        "the completed destination copy stands"
    );
    assert!(
        app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "sub"),
        "the destination listing refreshed despite the error"
    );
    // The error itself is deferred under the origin folder, where it shows on return.
    app.navigate(src_dir.path().to_path_buf());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("couldn’t remove")),
        "the failed removal is reported: {:?}",
        app.error
    );
}

#[test]
fn a_move_that_copies_but_cannot_remove_refreshes_the_destination() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let dest = root.join("dest");
    std::fs::create_dir(&dest).unwrap();
    let Ok(src_dir) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let sub = src_dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("item.txt"), "item").unwrap();
    if !different_devices(&sub, &dest) {
        return;
    }
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.navigate(dest.clone());
    app.settle_scan();
    assert!(
        !app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "item.txt"),
        "the destination starts without the item"
    );
    // The copy can read the source folder, but removing from it will fail.
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
    app.paster.request_paste(
        src_dir.path().to_path_buf(),
        dest.clone(),
        crate::app::Clipboard::new(vec![sub.join("item.txt")], true),
    );
    app.settle_paste();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(
        std::fs::read_to_string(dest.join("item.txt")).unwrap(),
        "item",
        "the completed copy stands at the destination"
    );
    assert!(
        app.listing
            .rows()
            .iter()
            .any(|entry| entry.name == "item.txt"),
        "the destination listing refreshed despite the error"
    );
    // The error itself is deferred under the origin folder, where it shows on return.
    app.navigate(src_dir.path().to_path_buf());
    app.settle_scan();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("couldn’t remove")),
        "the failed removal is reported: {:?}",
        app.error
    );
}

#[test]
fn duplicating_a_tree_with_a_nested_collision_stops_instead_of_retrying_forever() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let tree = root.join("tree");
    std::fs::create_dir(&tree).unwrap();
    let big = vec![0u8; 8 << 20];
    std::fs::write(tree.join("file1.bin"), &big).unwrap();
    std::fs::write(tree.join("file2.bin"), &big).unwrap();
    let mut app = super::super::App::open_with(root.clone(), Settings::default());
    app.settle_scan();
    app.select_id("f:tree");

    // Occupy the names inside the attempt's destination folder as soon as it is
    // created (spin, no sleep), as a twin on a case-folding volume would: the
    // copy then fails on a child, not the top-level name. One injection is
    // enough — a retry would find the names free again and succeed.
    let top = root.join("tree copy");
    let writer_top = top.clone();
    let writer = std::thread::spawn(move || {
        for _ in 0..20_000_000 {
            if writer_top.exists() {
                break;
            }
            std::hint::spin_loop();
        }
        std::fs::write(writer_top.join("file2.bin"), "occupant").is_ok()
            && std::fs::write(writer_top.join("file1.bin"), "occupant").is_ok()
    });
    app.duplicate_selection();
    app.settle_paste();
    assert!(writer.join().unwrap(), "the nested collision was injected");

    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Couldn’t duplicate")),
        "the nested collision is an error, reached and reported: {:?}",
        app.error
    );
    assert!(!top.exists(), "no partial duplicate is left standing");
}
