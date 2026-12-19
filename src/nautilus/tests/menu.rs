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

    // The rescan saw old.sh only; new.sh arrives before the debounced host worker takes its
    // own Scripts snapshot.
    let new = scripts.join("new.sh");
    std::fs::write(&new, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
    let wait = Instant::now();
    while !started.exists() {
        assert!(
            wait.elapsed() < Duration::from_secs(2),
            "the host did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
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
        ["new.sh", "old.sh"],
        "the newer host snapshot replaces the older rescan"
    );
}
