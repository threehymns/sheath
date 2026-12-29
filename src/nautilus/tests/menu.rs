use super::*;
use std::time::{Duration, Instant};

#[test]
fn a_fresh_scripts_rescan_is_kept_until_the_host_answer_lands() {
    use std::os::unix::fs::PermissionsExt;

    if python().is_none() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let extensions = root.path().join("extensions");
    let scripts = root.path().join("scripts");
    let view = root.path().join("view");
    std::fs::create_dir_all(&extensions).unwrap();
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::create_dir_all(&view).unwrap();
    let target = view.join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let started = extensions.join("started");
    let release = extensions.join("release");
    std::fs::write(
        extensions.join("nautilus-gate.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Gate(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        open(os.path.join(here, "started"), "w").close()
        while not os.path.exists(os.path.join(here, "release")):
            time.sleep(0.01)
        return [Nautilus.MenuItem(name="Gate::item", label="Gate")]
"#,
    )
    .unwrap();
    let old = scripts.join("old.sh");
    std::fs::write(&old, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut menu = Menu::at(vec![extensions.clone()]);
    menu.scripts = Some(scripts.clone());
    let targets = [target.clone()];

    // Preloading snapshots the old Scripts list on its worker before the host answers.
    menu.preload(&targets, &view);
    let wait = Instant::now();
    while !started.exists() {
        assert!(
            wait.elapsed() < Duration::from_secs(2),
            "the host did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // The Scripts change after that snapshot, and the menu opens before the host answers.
    std::fs::remove_file(&old).unwrap();
    let new = scripts.join("new.sh");
    std::fs::write(&new, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
    menu.open_files(&targets, &view);
    let scan_wait = Instant::now();
    while menu.scanning_scripts() {
        menu.land_scripts();
        assert!(
            scan_wait.elapsed() < Duration::from_secs(2),
            "the rescan did not finish"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    // Let the host answer with its older Scripts snapshot.
    std::fs::write(&release, "").unwrap();
    let mut answered = false;
    for _ in 0..2_000 {
        menu.land_scripts();
        if let Some(result) = menu.land() {
            result.expect("the host listed the items");
            answered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(answered, "the host did not answer");
    let labels: Vec<&str> = menu
        .items()
        .iter()
        .find(|item| item.label == "Scripts")
        .map(|item| {
            item.children
                .iter()
                .map(|child| child.label.as_str())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        labels,
        ["new.sh"],
        "the fresh rescan replaces the older snapshot"
    );
}

#[test]
fn a_newer_host_snapshot_outranks_an_older_scripts_rescan() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let scripts = root.path().join("scripts");
    let view = root.path().join("view");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::create_dir_all(&view).unwrap();
    let target = view.join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let old = scripts.join("old.sh");
    std::fs::write(&old, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ask = Ask::Files {
        targets: vec![target.clone()],
        folder: view.clone(),
    };
    let older = scripts::discover(&scripts);
    let older_at = scripts::snapshot_stamp();
    let new = scripts.join("new.sh");
    std::fs::write(&new, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
    let newer = scripts::discover(&scripts);
    let newer_at = scripts::snapshot_stamp();
    assert!(newer_at > older_at);

    let mut menu = Menu::at(Vec::new());
    menu.show_for_test(ask.clone());
    menu.seed_fresh_scripts(ask.clone(), older, older_at);
    let answer = Answer::new(ask, Ok(Vec::new()), newer, newer_at, 0);
    menu.accept_answer(answer).expect("the host answer lands");
    let labels: Vec<&str> = menu
        .items()
        .iter()
        .find(|item| item.label == "Scripts")
        .map(|item| {
            item.children
                .iter()
                .map(|child| child.label.as_str())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        labels,
        ["new.sh", "old.sh"],
        "the newer host snapshot replaces the older rescan"
    );
}

#[test]
fn all_outstanding_activation_results_are_kept_until_polled() {
    use std::sync::mpsc;

    let mut menu = Menu::at(Vec::new());
    let (pending_tx, pending_rx) = mpsc::channel();
    let (failed_tx, failed_rx) = mpsc::channel();
    failed_tx
        .send(Err("the second action failed".into()))
        .unwrap();
    menu.push_activation_for_test(failed_rx);
    menu.push_activation_for_test(pending_rx);
    let first = menu.land_activation().expect("the failed result lands");
    assert_eq!(first.unwrap_err(), "the second action failed");
    assert!(
        menu.land_activation().is_none(),
        "the pending activation is still retained"
    );
    drop(pending_tx);
    let second = menu.land_activation().expect("the dropped result lands");
    assert!(second.unwrap_err().contains("stopped"));
}

#[test]
fn suspending_a_menu_drops_a_listing_queued_behind_another_request() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join("release");
    let calls = dir.path().join("calls");
    std::fs::write(
        dir.path().join("nautilus-queued.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Queued(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        with open(os.path.join(here, "calls"), "a") as handle:
            handle.write("call\n")
        while not os.path.exists(os.path.join(here, "release")):
            time.sleep(0.01)
        return [Nautilus.MenuItem(name="Queued::item", label="Queued")]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = std::sync::Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let first = {
        let host = host.clone();
        let target = target.clone();
        std::thread::spawn(move || host.files(&[target]))
    };
    let started = Instant::now();
    while !calls.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the first listing did not reach the host"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut menu = Menu::with(host.clone());
    menu.scripts = None;
    menu.open_files(std::slice::from_ref(&target), dir.path());
    // Outlast the 120 ms debounce so the worker is waiting on the host request lock.
    std::thread::sleep(Duration::from_millis(300));
    menu.suspend();
    std::fs::write(&release, "").unwrap();
    first.join().unwrap().expect("the first listing answered");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        std::fs::read_to_string(&calls).unwrap(),
        "call\n",
        "a suspended listing must not reach the provider"
    );
    assert!(menu.land().is_none());
    host.stop();
}

#[test]
fn a_busy_host_error_is_retried_after_the_retired_work_finishes() {
    let folder = std::path::PathBuf::from("/view");
    let ask = Ask::Folder(folder.clone());
    let mut menu = Menu::at(Vec::new());
    menu.scripts = None;
    menu.show_for_test(ask.clone());
    let answer = Answer::new(
        ask.clone(),
        Err(crate::nautilus::host::RETIRED_BUSY.into()),
        Vec::new(),
        0,
        0,
    );
    assert_eq!(
        menu.accept_answer(answer).unwrap_err(),
        crate::nautilus::host::RETIRED_BUSY
    );
    let wait = menu
        .retry_in()
        .expect("a busy host schedules a retry after retired work finishes");
    assert!(wait <= Duration::from_secs(1));
    menu.preload(&[], &folder);
    assert!(
        menu.land().is_none(),
        "the menu waits before it asks the busy host again"
    );
    std::thread::sleep(wait + Duration::from_millis(20));
    menu.preload(&[], &folder);
    let started = Instant::now();
    loop {
        if let Some(result) = menu.land() {
            result.expect("the retried request lists the menu");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the retried request did not answer"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(menu.retry_in().is_none());
}

#[test]
fn a_same_scripts_rescan_keeps_the_open_submenu() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let scripts = root.path().join("scripts");
    let view = root.path().join("view");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::create_dir_all(&view).unwrap();
    let target = view.join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let script = scripts.join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut menu = Menu::at(Vec::new());
    menu.scripts = Some(scripts);
    let targets = [target];
    menu.open_files(&targets, &view);
    let wait = Instant::now();
    loop {
        menu.land_scripts();
        if let Some(result) = menu.land() {
            result.expect("the Scripts are listed");
            break;
        }
        assert!(
            wait.elapsed() < Duration::from_secs(2),
            "the menu did not list"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(menu.items()[0].label, "Scripts");
    let index = menu.items()[0].index;

    menu.open_files(&targets, &view);
    menu.set_submenu(index, true);
    let wait = Instant::now();
    while menu.scanning_scripts() {
        assert!(
            !menu.land_scripts(),
            "a rescan with the same Scripts must not rebuild the menu"
        );
        assert!(menu.submenu_open(index), "the open submenu closed");
        assert!(
            wait.elapsed() < Duration::from_secs(2),
            "the rescan did not finish"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(menu.submenu_open(index));
}

#[test]
fn dropping_stale_extensions_on_a_scripts_rescan_keeps_the_redraw() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let scripts_dir = root.path().join("scripts");
    let view = root.path().join("view");
    std::fs::create_dir_all(&scripts_dir).unwrap();
    std::fs::create_dir_all(&view).unwrap();
    let target = view.join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let script = scripts_dir.join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let targets = [target];

    for preload_first in [true, false] {
        let host = std::sync::Arc::new(Host::new(Vec::new()));
        let mut menu = Menu::with(host.clone());
        menu.scripts = Some(scripts_dir.clone());
        let ask = Ask::Files {
            targets: targets.to_vec(),
            folder: view.clone(),
        };
        menu.show_for_test(ask.clone());
        let scripts = scripts::discover(&scripts_dir);
        let at = scripts::snapshot_stamp();
        menu.accept_answer(Answer::new(
            ask.clone(),
            Ok(vec![extension_item("Ext", "token-1")]),
            scripts.clone(),
            at,
            host.generation(),
        ))
        .expect("the listing lands");
        assert_eq!(menu.items().len(), 2);

        menu.seed_scripts_scan(ask, scripts, at);
        host.stop();

        let redraw = if preload_first {
            let redraw = menu.preload(&targets, &view);
            assert!(
                !menu.land_scripts(),
                "an unchanged Scripts rescan must not rebuild the menu"
            );
            redraw
        } else {
            menu.land_scripts()
        };
        assert!(!menu.scanning_scripts(), "the Scripts rescan was not ready");
        assert!(redraw, "dropping stale extensions must request a redraw");
        assert_eq!(menu.items().len(), 1, "only the Scripts remain");
        assert_eq!(menu.items()[0].label, "Scripts");
    }
}

#[test]
fn a_stale_host_generation_without_extension_items_keeps_the_open_submenu() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let scripts_dir = root.path().join("scripts");
    let view = root.path().join("view");
    std::fs::create_dir_all(&scripts_dir).unwrap();
    std::fs::create_dir_all(&view).unwrap();
    let target = view.join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let script = scripts_dir.join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let targets = [target];

    let host = std::sync::Arc::new(Host::new(Vec::new()));
    let mut menu = Menu::with(host.clone());
    menu.scripts = Some(scripts_dir.clone());
    let ask = Ask::Files {
        targets: targets.to_vec(),
        folder: view.clone(),
    };
    menu.show_for_test(ask.clone());
    let scripts = scripts::discover(&scripts_dir);
    let at = scripts::snapshot_stamp();
    menu.accept_answer(Answer::new(
        ask,
        Ok(Vec::new()),
        scripts,
        at,
        host.generation(),
    ))
    .expect("the listing lands");
    assert_eq!(menu.items().len(), 1);
    let index = menu.items()[0].index;

    menu.set_submenu(index, true);
    host.stop();
    assert!(
        !menu.preload(&targets, &view),
        "no extension items were dropped"
    );
    assert!(menu.submenu_open(index), "the open Scripts submenu closed");
    assert_eq!(menu.items().len(), 1);
}

fn extension_item(label: &str, token: &str) -> Item {
    Item {
        extension: std::path::PathBuf::from("/ext/action.py"),
        name: "Action::item".to_owned(),
        name_bytes: b"Action::item".to_vec(),
        label: label.to_owned(),
        sensitive: true,
        script: None,
        script_stamp: None,
        index: 0,
        provider: 0,
        position: 0,
        token: token.to_owned(),
        children: Vec::new(),
    }
}

#[test]
fn a_click_is_refused_when_a_rebuild_replaces_the_drawn_action() {
    let ask = Ask::Folder(std::path::PathBuf::from("/view"));
    let mut menu = Menu::at(Vec::new());
    menu.show_for_test(ask.clone());
    menu.accept_answer(Answer::new(
        ask.clone(),
        Ok(vec![extension_item("First", "token-1")]),
        Vec::new(),
        0,
        0,
    ))
    .expect("the first answer lands");
    let click = menu
        .click(&menu.items()[0])
        .expect("the drawn item can be clicked");
    menu.accept_answer(Answer::new(
        ask,
        Ok(vec![extension_item("Second", "token-2")]),
        Vec::new(),
        0,
        0,
    ))
    .expect("the rebuilt answer lands");
    let error = menu.activate(&click).unwrap_err();
    assert!(error.contains("menu changed"), "{error}");
}

#[test]
fn a_click_is_refused_when_the_selection_changed() {
    let first = Ask::Folder(std::path::PathBuf::from("/one"));
    let second = Ask::Folder(std::path::PathBuf::from("/two"));
    let mut menu = Menu::at(Vec::new());
    menu.show_for_test(first.clone());
    menu.accept_answer(Answer::new(
        first,
        Ok(vec![extension_item("First", "token-1")]),
        Vec::new(),
        0,
        0,
    ))
    .expect("the first answer lands");
    let click = menu
        .click(&menu.items()[0])
        .expect("the drawn item can be clicked");
    menu.close();
    menu.show_for_test(second.clone());
    menu.accept_answer(Answer::new(
        second,
        Ok(vec![extension_item("First", "token-1")]),
        Vec::new(),
        0,
        0,
    ))
    .expect("the other selection lands");
    let error = menu.activate(&click).unwrap_err();
    assert!(error.contains("selection changed"), "{error}");
}
