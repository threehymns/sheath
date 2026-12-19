use super::*;

#[test]
fn a_host_stuck_while_loading_is_killed_on_timeout() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    std::fs::write(
        dir.path().join("nautilus-stuck.py"),
        r#"
import os
import time

with open(os.path.join(os.path.dirname(__file__), "pid"), "w") as handle:
    handle.write(str(os.getpid()))
time.sleep(30)
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let error = host.files(std::slice::from_ref(&target)).unwrap_err();
    assert!(error.contains("took too long"), "{error}");
    let pid = std::fs::read_to_string(&pid_file).expect("the host wrote its pid before blocking");
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "the stuck loading host was left running"
    );
}

#[test]
fn a_replaced_host_invalidates_cached_menu_items_until_relisted() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let mut menu = Menu::with(host.clone());
    menu.scripts = None;
    menu.open_files(std::slice::from_ref(&target), dir.path());
    land(&mut menu);
    assert_eq!(menu.items().len(), 1);

    host.stop();
    menu.activate(0).expect("the click is queued");
    let started = std::time::Instant::now();
    let outcome = loop {
        if let Some(result) = menu.land_activation() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the stale activation did not land"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let error = outcome.unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    assert!(
        !dir.path().join("marker").exists(),
        "an item from the stopped host ran anyway"
    );

    menu.open_files(std::slice::from_ref(&target), dir.path());
    assert!(
        menu.items().is_empty(),
        "items from the replaced host are dropped at once"
    );
    land(&mut menu);
    assert_eq!(menu.items().len(), 1);
    menu.activate(0).expect("the fresh item is queued");
    let started = std::time::Instant::now();
    loop {
        if let Some(result) = menu.land_activation() {
            result.expect("the fresh host accepts the action");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the fresh activation did not land"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    await_marker(&dir.path().join("marker"), "Test::hello\n");
}

#[test]
fn columns_and_attributes_reload_after_the_host_is_replaced() {
    if python().is_none() {
        return;
    }
    let dir = info_extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let mut columns = Columns::with(host.clone());
    let mut attributes = Attributes::with(host.clone());
    let state = ["state".to_owned()];
    let paths = std::slice::from_ref(&target);

    columns.preload();
    let started = std::time::Instant::now();
    let result = loop {
        if let Some(result) = columns.land() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the columns did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    result.expect("the host lists the columns");
    assert_eq!(columns.columns().len(), 1);

    attributes.preload(&state, paths, 1);
    let started = std::time::Instant::now();
    let result = loop {
        if let Some(result) = attributes.land() {
            break result;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the attributes did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    result.expect("the host lists the attributes");
    assert_eq!(attributes.get(&target, "state"), "ready");

    host.stop();
    columns.preload();
    assert!(
        columns.columns().is_empty(),
        "columns from the replaced host are dropped"
    );
    attributes.preload(&state, paths, 1);
    assert_eq!(
        attributes.get(&target, "state"),
        "",
        "attributes from the replaced host are dropped"
    );
    let started = std::time::Instant::now();
    let mut columns_back = false;
    let mut attributes_back = false;
    while !(columns_back && attributes_back) {
        if let Some(result) = columns.land() {
            result.expect("the fresh host lists the columns");
            columns_back = true;
        }
        if let Some(result) = attributes.land() {
            result.expect("the fresh host lists the attributes");
            attributes_back = true;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the columns or attributes did not reload"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(columns.columns().len(), 1);
    assert_eq!(attributes.get(&target, "state"), "ready");
}
