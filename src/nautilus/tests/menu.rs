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
