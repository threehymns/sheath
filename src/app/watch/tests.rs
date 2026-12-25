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
    let before = Instant::now();
    watch.start(dir.path(), wake);

    let mut installed = 0;
    let mut opened_at = None;
    for _ in 0..400 {
        let polled = watch.poll();
        if polled.installed {
            installed += 1;
            opened_at = polled.opened_at;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(installed, 1, "a watcher that opens asks for one read");
    assert!(
        opened_at.is_some_and(|at| at >= before),
        "a landed watcher reports a registration timestamp at or after start"
    );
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
    let written =
        Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content))).add_path(deep.clone());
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

#[cfg(not(target_arch = "wasm32"))]
fn test_app(dir: &std::path::Path) -> crate::app::App {
    let mut app =
        crate::app::App::open_with(dir.to_path_buf(), crate::settings::Settings::default());
    app.store = crate::config::Store::none();
    app.keybinds = crate::keybinds::Keybinds::defaults();
    app.recorders = crate::keybinds::Keybinds::recorders();
    app.views = crate::views::Views::default();
    app.rules = crate::rules::Rules::default();
    app.rule_error = None;
    app.settle_scan();
    app
}

#[cfg(not(target_arch = "wasm32"))]
fn test_runtime(app: crate::app::App) -> rune::Runtime<crate::app::App> {
    let text =
        rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let mut rt = rune::Runtime::with_text(
        app,
        crate::ui::view,
        (1180.0, 760.0),
        rune::Env::new(true, 2.0),
        text,
    );
    rt.poll = Some(crate::app::poll);
    rt
}

#[cfg(not(target_arch = "wasm32"))]
fn land_scan_at(app: &mut crate::app::App, began: Instant, error: Option<&str>) {
    let path = app.cwd.clone();
    let sort = app.sort.clone();
    let folders_first = app.config.folders_first;
    let error = error.map(str::to_owned);
    app.scan
        .request(path.clone(), move |_| crate::app::scan::Scan {
            path,
            entries: Vec::new(),
            error,
            archived: false,
            keep: None,
            sort,
            folders_first,
            began,
            sorted: true,
        });
    while app.scan.is_pending() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(app.land_scan(), "the synthetic scan lands");
}

#[cfg(not(target_arch = "wasm32"))]
fn row_names(app: &crate::app::App) -> Vec<&str> {
    (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.name.as_str())
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_scan_clears_coverage_and_still_reconciles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.md"), "hello").unwrap();
    let mut app = test_app(dir.path());
    let opened = Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let after_open = Instant::now();

    // A prior successful scan after registration establishes coverage...
    land_scan_at(&mut app, after_open, None);
    assert_eq!(app.last_scan_began, Some(after_open));

    // ...and a subsequent failed scan must drop it rather than record or keep a stamp.
    land_scan_at(&mut app, Instant::now(), Some("EMFILE"));
    assert_eq!(
        app.last_scan_began, None,
        "a failed scan must not record or retain watcher coverage"
    );

    app.watch.pending_install = true;
    app.watch.pending_opened_at = Some(opened);
    let before = app.scan_landings();
    let mut rt = test_runtime(app);
    rt.frame(0.1);
    rt.state.settle_scan();

    assert_eq!(
        rt.state.scan_landings(),
        before + 1,
        "a failed scan triggers a reconcile read when the watcher installs"
    );
    assert_eq!(rt.state.error, None, "the reconcile read clears the error");
    assert_eq!(row_names(&rt.state), vec!["notes.md"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_successful_scan_after_registration_skips_reconcile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.md"), "hello").unwrap();
    let mut app = test_app(dir.path());
    let opened = Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let began = Instant::now();
    land_scan_at(&mut app, began, None);

    app.watch.pending_install = true;
    app.watch.pending_opened_at = Some(opened);
    let before = app.scan_landings();
    let mut rt = test_runtime(app);
    rt.frame(0.1);
    rt.state.settle_scan();

    assert!(!rt.state.reconcile_owed);
    assert_eq!(
        rt.state.scan_landings(),
        before,
        "a successful scan begun at or after registration skips the reconcile read"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_scan_before_registration_still_reconciles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.md"), "hello").unwrap();
    let mut app = test_app(dir.path());
    let began = Instant::now();
    land_scan_at(&mut app, began, None);
    std::fs::write(dir.path().join("arrived.txt"), "gap").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let opened = Instant::now();

    app.watch.pending_install = true;
    app.watch.pending_opened_at = Some(opened);
    let before = app.scan_landings();
    let mut rt = test_runtime(app);
    rt.frame(0.1);
    rt.state.settle_scan();

    assert_eq!(
        rt.state.scan_landings(),
        before + 1,
        "a scan begun before watcher registration must reconcile the unmonitored gap"
    );
    assert!(
        row_names(&rt.state).contains(&"arrived.txt"),
        "the reconcile read picks up files created before registration"
    );
}
