use super::helpers::*;
use rune::WheelEvent;
use std::fs;

/// The inotify instances this process holds open that watch any of `paths`; a count that
/// keeps climbing means leaked watchers. Matching the watched inodes keeps watchers opened
/// by other tests running in parallel out of the count.
/// The major and minor numbers of a Linux `st_dev`, decoded from glibc's `dev_t` layout.
#[cfg(target_os = "linux")]
fn dev_major_minor(dev: u64) -> (u32, u32) {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xffff_f000);
    let minor = (dev & 0xff) | ((dev >> 12) & 0xffff_ff00);
    (major as u32, minor as u32)
}

/// The device number as `/proc/self/fdinfo` prints it: `(major << 20) | minor`.
#[cfg(target_os = "linux")]
fn fdinfo_dev(dev: u64) -> u64 {
    let (major, minor) = dev_major_minor(dev);
    (u64::from(major) << 20) | u64::from(minor)
}

#[cfg(target_os = "linux")]
fn inotify_instances_watching(paths: &[&std::path::Path]) -> usize {
    use std::os::unix::fs::MetadataExt;
    let watched: Vec<String> = paths
        .iter()
        .filter_map(|path| fs::metadata(path).ok())
        .map(|meta| format!("ino:{:x} sdev:{:x}", meta.ino(), fdinfo_dev(meta.dev())))
        .collect();
    let Ok(fds) = fs::read_dir("/proc/self/fd") else {
        return 0;
    };
    fds.flatten()
        .filter(|fd| {
            fs::read_link(fd.path())
                .map(|target| target.to_string_lossy().contains("inotify"))
                .unwrap_or(false)
        })
        .filter(|fd| {
            fs::read_to_string(format!(
                "/proc/self/fdinfo/{}",
                fd.file_name().to_string_lossy()
            ))
            .is_ok_and(|info| watched.iter().any(|needle| info.contains(needle)))
        })
        .count()
}

#[cfg(target_os = "linux")]
#[test]
fn fdinfo_device_encoding_uses_the_kernel_layout() {
    assert_eq!(fdinfo_dev(0x801), 0x800001, "device 8:1");
    assert_eq!(fdinfo_dev(0x34), 0x34, "device 0:52");
    assert_eq!(
        fdinfo_dev(0x120006783459a),
        (0x12345 << 20) | 0x6789a,
        "large major and minor numbers"
    );
}

fn shown(app: &crate::app::App, name: &str) -> bool {
    (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .any(|entry| entry.name == name)
}

/// Frames the runtime until `done` holds of the app, so a wait for a watcher's worker and the
/// frame that lands it is one loop however many frames that takes.
fn until(rt: &mut rune::Runtime<crate::app::App>, done: impl Fn(&crate::app::App) -> bool) -> bool {
    for _ in 0..100 {
        rt.frame(0.1);
        if done(&rt.state) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    done(&rt.state)
}

#[test]
fn a_file_added_by_someone_else_lands_in_the_list() {
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        !shown(&rt.state, "dropped.txt"),
        "the folder starts without it"
    );

    fs::write(dir.path().join("dropped.txt"), "x").unwrap();
    assert!(
        until(&mut rt, |state| shown(state, "dropped.txt")),
        "the watcher reloaded the folder the file landed in"
    );
}

// A watch update above the reading position must not push the rows the reader is on.
#[test]
fn a_file_added_above_the_view_leaves_the_rows_where_they_are() {
    let dir = long_folder(60);
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    for _ in 0..3 {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let scrolled = scroll_offset(&rt);
    assert!(scrolled > 100.0, "the list is scrolled down: {scrolled}");
    let row = rt
        .find("f:file20.txt")
        .expect("a row below the top is on screen")
        .1;

    fs::write(dir.path().join("000-arrived.txt"), "x").unwrap();
    assert!(
        until(&mut rt, |state| shown(state, "000-arrived.txt")),
        "the watcher landed a file above the view"
    );
    let after = rt
        .find("f:file20.txt")
        .expect("the same row is still on screen")
        .1;
    assert!(
        (after - row).abs() < 1.0,
        "the row the reader was on stayed put: {row} -> {after}"
    );
}

#[test]
fn a_watcher_that_opens_during_a_search_reads_after_the_search_clears() {
    let dir = fixture();
    let mut app = app(&dir);
    // The file lands after the folder was listed and before the watcher exists: only the read a
    // landed watcher asks for can find it.
    fs::write(dir.path().join("arrived-before.txt"), "x").unwrap();
    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();

    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the watcher opens while the search is showing"
    );
    assert!(
        !rt.state.is_scanning(),
        "the read it asks for waits while the search owns the list"
    );

    rt.state.search.clear();
    rt.state.apply_filter();
    assert!(
        !shown(&rt.state, "arrived-before.txt"),
        "the parked rows predate the file"
    );

    assert!(
        until(&mut rt, |state| shown(state, "arrived-before.txt")),
        "the deferred read runs once the folder is on screen again"
    );
}

#[test]
fn a_file_removed_by_someone_else_leaves_the_list() {
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(shown(&rt.state, "notes.md"), "the folder starts with it");

    fs::remove_file(dir.path().join("notes.md")).unwrap();
    assert!(
        until(&mut rt, |state| !shown(state, "notes.md")),
        "the watcher dropped the row the file left behind"
    );
}

#[test]
fn the_watcher_follows_the_window_to_another_folder() {
    let dir = fixture();
    let other = tempfile::tempdir().unwrap();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.navigate(other.path().to_path_buf());
    rt.frame(0.1);

    fs::write(dir.path().join("left-behind.txt"), "x").unwrap();
    fs::write(other.path().join("arrived.txt"), "x").unwrap();
    assert!(
        until(&mut rt, |state| shown(state, "arrived.txt")),
        "the new folder is watched"
    );
    assert!(
        !shown(&rt.state, "left-behind.txt"),
        "the folder left behind is not on screen"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn switching_folders_leaves_no_watcher_behind() {
    let dir = fixture();
    let other = tempfile::tempdir().unwrap();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    app.settle_scan();
    let first = inotify_instances_watching(&[dir.path(), other.path()]);
    assert_eq!(first, 1, "the folder is watched to begin with");

    for _ in 0..20 {
        app.navigate(other.path().to_path_buf());
        app.settle_scan();
        app.navigate(dir.path().to_path_buf());
        app.settle_scan();
    }
    assert_eq!(
        app.watchers(),
        1,
        "the app holds one watcher after twenty switches, not one per visit"
    );
    let mut left = inotify_instances_watching(&[dir.path(), other.path()]);
    for _ in 0..100 {
        if left <= first {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        left = inotify_instances_watching(&[dir.path(), other.path()]);
    }
    assert_eq!(
        left, first,
        "twenty switches hold one watcher, not twenty: {left} against {first}"
    );
}

#[test]
fn a_folder_switch_opens_its_watcher_off_the_main_thread() {
    // Opening a watcher reads the folder, so a slow drive must not hold up the frame.
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the folder starts watched");

    app.navigate(dir.path().join("alpha"));
    assert_eq!(
        app.watchers(),
        0,
        "the new folder's watcher is still opening"
    );

    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the switch leaves one watcher");
}

// A preview opens its picture, and listing a folder reads it: neither may count as a change,
// or the reload that follows would open the same file again, in a loop.
#[test]
fn opening_a_file_is_not_a_change_to_its_folder() {
    use notify::event::{AccessKind, AccessMode, DataChange, ModifyKind};
    use notify::{Event, EventKind};
    use std::path::Path;

    let dir = Path::new("/tmp/photos");
    let access = Event::new(EventKind::Access(AccessKind::Open(AccessMode::Any)))
        .add_path(dir.join("photo.jpg"));
    assert!(
        !crate::app::changed(&access, dir),
        "opening a file to read it is not a change"
    );

    let written = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
        .add_path(dir.join("photo.jpg"));
    assert!(
        crate::app::changed(&written, dir),
        "writing a file is a change"
    );

    let elsewhere = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
        .add_path(Path::new("/tmp/other/photo.jpg").to_path_buf());
    assert!(
        !crate::app::changed(&elsewhere, dir),
        "another folder's files are not this folder's change"
    );
}

#[test]
fn deleting_the_open_folder_opens_its_parent() {
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the starting folder is watched"
    );

    let inner = dir.path().join("alpha");
    rt.state.navigate(inner.clone());
    assert!(
        until(&mut rt, |state| state.cwd == inner && state.watchers() == 1),
        "the inner folder is open and watched"
    );

    fs::remove_dir(&inner).unwrap();
    assert!(
        until(&mut rt, |state| state.cwd == dir.path()),
        "deleting the open folder opens its parent instead of stranding the window"
    );
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the parent is watched where the window landed"
    );
}

#[test]
fn renaming_the_open_folder_opens_its_parent() {
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the starting folder is watched"
    );

    let inner = dir.path().join("alpha");
    rt.state.navigate(inner.clone());
    assert!(
        until(&mut rt, |state| state.cwd == inner && state.watchers() == 1),
        "the inner folder is open and watched"
    );

    fs::rename(&inner, dir.path().join("moved")).unwrap();
    assert!(
        until(&mut rt, |state| state.cwd == dir.path()),
        "renaming the open folder opens its parent instead of stranding the window"
    );
}

#[test]
fn a_folder_that_cannot_be_watched_says_so_once() {
    let dir = fixture();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the starting folder is watched"
    );

    // A folder that is not there cannot be watched: the worker's failure reaches the frame
    // as a sticky notice rather than leaving the folder silently unwatched.
    rt.state.navigate(dir.path().join("gone"));
    assert!(
        until(&mut rt, |state| state.notices.entries().iter().any(
            |entry| entry.options.file == "watch" && entry.options.sticky
        )),
        "the failure is reported on a notice that waits instead of fading"
    );
    assert_eq!(
        rt.state.watchers(),
        0,
        "the folder is left unwatched rather than watched badly"
    );

    let id = rt
        .state
        .notices
        .entries()
        .iter()
        .find(|entry| entry.options.file == "watch")
        .map(|entry| entry.id)
        .expect("the watch notice is on the stack");
    rt.state.dismiss_notice(id);
    for _ in 0..20 {
        rt.frame(0.1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        !rt.state
            .notices
            .entries()
            .iter()
            .any(|entry| entry.options.file == "watch"),
        "the failure is reported once, not retried into a fresh toast"
    );
    assert_eq!(
        rt.state.watchers(),
        0,
        "no watcher is retried behind the notice"
    );
}

// The folder's own removal and rename arrive on its own path, where `changed` filters them
// out; they are the events that strand a window, so they are told apart from a child's.
#[test]
fn the_folders_own_removal_and_rename_are_gone_but_a_childs_are_changes() {
    use notify::event::{AccessKind, AccessMode, ModifyKind, RemoveKind, RenameMode};
    use notify::{Event, EventKind};
    use std::path::Path;

    let dir = Path::new("/tmp/photos/album");
    let child = dir.join("photo.jpg");

    let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(dir.to_path_buf());
    assert!(
        crate::app::gone_event(&removed, dir),
        "the watched folder itself removed is gone"
    );
    assert!(
        !crate::app::changed(&removed, dir),
        "and is not a change in its listing"
    );

    let moved = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
        .add_path(dir.to_path_buf());
    assert!(
        crate::app::gone_event(&moved, dir),
        "the watched folder itself moved away is gone"
    );

    let child_removed = Event::new(EventKind::Remove(RemoveKind::File)).add_path(child.clone());
    assert!(
        !crate::app::gone_event(&child_removed, dir),
        "a file removed from the folder is not the folder gone"
    );
    assert!(
        crate::app::changed(&child_removed, dir),
        "and is a change in its listing"
    );

    let child_moved =
        Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From))).add_path(child);
    assert!(
        !crate::app::gone_event(&child_moved, dir),
        "a file renamed in the folder is not the folder gone"
    );

    let opened = Event::new(EventKind::Access(AccessKind::Open(AccessMode::Any)))
        .add_path(dir.to_path_buf());
    assert!(
        !crate::app::gone_event(&opened, dir),
        "opening the folder itself is not it gone"
    );

    let elsewhere = Event::new(EventKind::Remove(RemoveKind::Folder))
        .add_path(Path::new("/tmp/other/album").to_path_buf());
    assert!(
        !crate::app::gone_event(&elsewhere, dir),
        "another folder removed is not this one gone"
    );
}

#[test]
fn a_gone_folder_targets_its_nearest_surviving_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let kept = dir.path().join("kept");
    fs::create_dir(&kept).unwrap();

    assert_eq!(
        crate::app::gone_target(&kept.join("gone").join("deeper"), crate::vfs::is_dir),
        Some(kept.clone()),
        "the nearest surviving ancestor is where the window goes"
    );
    assert_eq!(
        crate::app::gone_target(&kept, crate::vfs::is_dir),
        Some(dir.path().to_path_buf()),
        "a folder that has gone is replaced by its parent"
    );
    assert_eq!(
        crate::app::gone_target(&kept, |_| false),
        None,
        "with no surviving ancestor the caller falls back to home"
    );
}

#[test]
fn a_change_deep_in_the_tree_reaches_the_search_showing() {
    let dir = fixture();
    fs::create_dir_all(dir.path().join("alpha").join("deep")).unwrap();
    fs::write(
        dir.path().join("alpha").join("deep").join("notes-deep.md"),
        "x",
    )
    .unwrap();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the folder starts watched"
    );

    rt.state.search = rune::TextEdit::new("notes");
    rt.state.apply_filter();
    rt.state.settle_find();
    assert!(
        shown(&rt.state, "notes-deep.md"),
        "the deep match is on screen"
    );
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the search retargets the watch recursively and it opens"
    );

    fs::write(
        dir.path().join("alpha").join("deep").join("notes-late.md"),
        "x",
    )
    .unwrap();
    assert!(
        until(&mut rt, |state| shown(state, "notes-late.md")),
        "a deep change reaches the showing search through the recursive watch"
    );
}

#[test]
fn clearing_a_search_keeps_the_recursive_watcher() {
    let dir = fixture();
    fs::create_dir_all(dir.path().join("alpha").join("deep")).unwrap();
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the folder starts watched");

    app.search = rune::TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the search watcher is open");

    // Clearing flips only the callback filter: the recursive watcher stays installed,
    // so it is still open synchronously, before any settle could land a respawn.
    app.search.clear();
    app.apply_filter();
    assert_eq!(
        app.watchers(),
        1,
        "clearing the search does not respawn the watcher"
    );

    // The deep coverage staying open must not deliver deep changes to the plain
    // listing: the callback filters them out while no search is showing.
    let mut rt = runtime(app);
    rt.frame(0.0);
    fs::write(
        dir.path().join("alpha").join("deep").join("notes-late.md"),
        "x",
    )
    .unwrap();
    for _ in 0..20 {
        rt.frame(0.1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !shown(&rt.state, "notes-late.md"),
        "a deep change does not reach the plain listing"
    );
}

#[test]
fn visiting_several_folders_leaves_nothing_waking_the_idle_window() {
    let first = fixture();
    let other = tempfile::tempdir().unwrap();
    let mut folders = vec![first.path().to_path_buf()];
    for i in 0..6 {
        let folder = other.path().join(format!("folder-{i}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(format!("note-{i}.txt")), "x").unwrap();
        folders.push(folder);
    }
    let mut app = app(&first);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert!(
        until(&mut rt, |state| state.watchers() == 1),
        "the starting folder is watched"
    );

    for folder in folders.iter().skip(1) {
        rt.state.navigate(folder.clone());
        assert!(
            until(&mut rt, |state| state.cwd.as_path() == folder.as_path()
                && state.watchers() == 1),
            "each visited folder gets its watcher"
        );
        // Let the watcher's reconcile read and its scan land before moving on.
        for _ in 0..3 {
            rt.frame(0.1);
        }
    }
    for _ in 0..3 {
        rt.frame(0.1);
    }
    let deadline = rt.wake_deadline();
    assert!(
        deadline.is_none(),
        "an idle window after visiting several folders asked for a wake at {deadline:?}"
    );
}
