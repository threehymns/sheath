use super::*;

#[test]
fn a_landed_watcher_asks_for_one_reconciliation() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let mut watch = Watch::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    let wake: Waker = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    watch.start(dir.path(), wake);

    let mut installed = 0;
    for _ in 0..400 {
        if watch.poll().installed {
            installed += 1;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(installed, 1, "a watcher that opens asks for one read");
    assert_eq!(watch.watchers(), 1, "the watcher is open");
    // No folder event happened, so any wake came from the open landing its read.
    for _ in 0..100 {
        if wakes.load(Ordering::SeqCst) > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        wakes.load(Ordering::SeqCst) > 0,
        "the open watcher wakes the window instead of waiting for a click"
    );
    for _ in 0..5 {
        assert!(
            !watch.poll().installed,
            "the reconciliation is asked for once, not every frame"
        );
    }
}

#[test]
fn recursive_changes_reach_below_but_the_folders_own_events_are_still_gone() {
    use notify::event::{AccessKind, AccessMode, DataChange, ModifyKind, RemoveKind};
    use notify::{Event, EventKind};
    use std::path::Path;

    let dir = Path::new("/tmp/photos/album");
    let deep = dir.join("sub").join("deep").join("notes.md");
    let written = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
        .add_path(deep.clone());
    assert!(
        changed_in(&written, dir, true),
        "in recursive mode a change two folders down reaches the search"
    );
    assert!(
        !changed(&written, dir),
        "in a plain listing only direct children are changes"
    );

    let opened =
        Event::new(EventKind::Access(AccessKind::Open(AccessMode::Any))).add_path(deep.clone());
    assert!(
        !changed_in(&opened, dir, true),
        "opening a deep file to read it is still not a change"
    );

    let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(dir.to_path_buf());
    assert!(
        gone_event(&removed, dir),
        "the folder itself removed is gone"
    );
    assert!(
        !changed_in(&removed, dir, true),
        "and never a recursive change, so it cannot mask the gone"
    );

    let deep_removed = Event::new(EventKind::Remove(RemoveKind::File)).add_path(deep);
    assert!(
        !gone_event(&deep_removed, dir),
        "a deep file removed is not the watched folder gone"
    );
    assert!(
        changed_in(&deep_removed, dir, true),
        "and is a change a showing search must hear about"
    );

    let sibling = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
        .add_path(Path::new("/tmp/photos/album2/notes.md").to_path_buf());
    assert!(
        !changed_in(&sibling, dir, true),
        "a sibling whose name extends the folder's is not below it"
    );
}
