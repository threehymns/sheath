use super::*;
use std::path::Path;
use std::time::{Duration, Instant};

mod info;
mod timeout;

fn wait_for_text(path: &Path, want: &str, what: &str) {
    let started = Instant::now();
    loop {
        if std::fs::read_to_string(path).is_ok_and(|text| text == want) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(2), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_action_runs_on_the_provider_instance_that_offered_it() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-stateful.py"),
        r#"
import os
import threading
from gi.repository import Nautilus, GObject

class Stateful(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.ready = False
        threading.Timer(0.05, self.become_ready).start()

    def become_ready(self):
        self.ready = True
        self.emit_items_updated_signal()

    def get_file_items(self, *args):
        if not self.ready:
            return []
        item = Nautilus.MenuItem(name="Stateful::ready", label="Ready")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write("ran\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    host.columns().expect("the host answers a first request");
    let mut signalled = false;
    for _ in 0..400 {
        if host.take_update() {
            signalled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(signalled, "the timer announced the ready items");

    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "Ready");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host accepts the action");
    let marker = dir.path().join("marker");
    wait_for_text(&marker, "ran\n", "the callback did not run");
}

#[test]
fn activation_follows_the_menu_kind_that_offered_the_item() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-both.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Both(GObject.GObject, Nautilus.MenuProvider):
    def item(self, label, name):
        item = Nautilus.MenuItem(name="Both::same", label=label)
        item.connect("activate", self.activate, name)
        return item

    def get_file_items(self, *args):
        return [self.item("File action", "file")]

    def get_background_items(self, *args):
        return [self.item("Folder action", "folder")]

    def activate(self, item, name):
        marker = os.path.join(os.path.dirname(__file__), "marker-" + name)
        with open(marker, "a") as handle:
            handle.write(item.get_label() + "\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let files = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].label, "File action");
    let folders = host.background(dir.path()).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].label, "Folder action");

    host.activate(
        &files[0],
        &Ask::Files {
            targets: vec![target],
            folder: dir.path().to_path_buf(),
        },
    )
    .expect("the file action is accepted");
    host.activate(&folders[0], &Ask::Folder(dir.path().to_path_buf()))
        .expect("the folder action is accepted");
    let file_marker = dir.path().join("marker-file");
    let folder_marker = dir.path().join("marker-folder");
    wait_for_text(
        &file_marker,
        "File action\n",
        "the file callback did not run",
    );
    wait_for_text(
        &folder_marker,
        "Folder action\n",
        "the folder callback did not run",
    );
}

#[test]
fn duplicate_item_names_activate_the_provider_that_offered_them() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-duplicates.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class First(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Dup::same", label="First")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        with open(os.path.join(here, "marker"), "a") as handle:
            handle.write("first\n")

class Second(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Dup::same", label="Second")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        with open(os.path.join(here, "marker"), "a") as handle:
            handle.write("second\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "First");
    assert_eq!(items[1].label, "Second");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[1], &ask)
        .expect("the host activates the second provider's item");
    wait_for_text(
        &dir.path().join("marker"),
        "second\n",
        "the second provider's callback did not run",
    );
}

#[test]
fn activation_refuses_a_disabled_or_missing_item() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-off.py"),
        r#"
from gi.repository import Nautilus, GObject

class Off(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Off::item", label="Off")
        item.set_sensitive(False)
        return [item]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].sensitive);
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    let error = host.activate(&items[0], &ask).unwrap_err();
    assert!(error.contains("disabled"), "{error}");

    let mut missing = items[0].clone();
    missing.name = "Off::gone".to_owned();
    missing.name_bytes = b"Off::gone".to_vec();
    let error = host.activate(&missing, &ask).unwrap_err();
    assert!(error.contains("no longer offers"), "{error}");
}

#[test]
fn a_failing_callback_is_reported_as_a_notice() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-fail.py"),
        r#"
from gi.repository import Nautilus, GObject

class Fail(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Fail::boom", label="Boom")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        raise RuntimeError("broken action")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host accepts the action");
    let started = Instant::now();
    let notice = loop {
        if let Some(notice) = host.take_notice() {
            break notice;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the callback failure was not reported"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(notice.contains("Boom"), "{notice}");
    assert!(notice.contains("broken action"), "{notice}");
}

#[test]
fn a_click_runs_the_item_that_was_offered_not_a_relisted_one() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-shift.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Shift(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        label = "First" if self.listed == 1 else "Second"
        item = Nautilus.MenuItem(name="Shift::item", label=label)
        item.connect("activate", self.activate, label)
        return [item]

    def activate(self, item, label):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write(label + "\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let offered = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(offered[0].label, "First");
    let relisted = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(relisted[0].label, "Second");
    assert_eq!(relisted[0].name, offered[0].name);
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&offered[0], &ask)
        .expect("the offered item activates");
    wait_for_text(
        &dir.path().join("marker"),
        "First\n",
        "the click ran a different item from a newer listing",
    );
}

#[test]
fn a_stopped_host_revokes_queued_and_old_activations() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-stop.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Stop(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Stop::item", label="Stop")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write("ran\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    let generation = host.generation();
    host.stop();
    let error = host.activate_at(&items[0], &ask, generation).unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    let error = host.activate(&items[0], &ask).unwrap_err();
    assert!(error.contains("no longer offers"), "{error}");
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !dir.path().join("marker").exists(),
        "no callback ran after the host stopped"
    );
}

#[test]
fn a_timeout_keeps_an_accepted_callback_and_its_notice() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-slow.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

class Slow(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed > 1:
            time.sleep(10)
        item = Nautilus.MenuItem(name="Slow::item", label="Slow")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        time.sleep(4.0)
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write("done\n")
        raise RuntimeError("late failure")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target.clone()],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host accepts the action");
    let error = host.files(std::slice::from_ref(&target)).unwrap_err();
    assert!(error.contains("took too long"), "{error}");
    wait_for_text(
        &dir.path().join("marker"),
        "done\n",
        "the timeout interrupted the accepted callback",
    );
    let started = Instant::now();
    let notice = loop {
        if let Some(notice) = host.take_notice() {
            break notice;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the callback failure was not reported"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(notice.contains("late failure"), "{notice}");
}

#[test]
fn a_request_from_a_stopped_generation_does_not_start_a_host() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let started = dir.path().join("started");
    std::fs::write(
        dir.path().join("nautilus-import.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

open(os.path.join(os.path.dirname(__file__), "started"), "w").close()

class Imported(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Imported::item", label="Imported")]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let generation = host.generation();
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    std::fs::remove_file(&started).unwrap();
    host.stop();
    let error = host
        .files_at(std::slice::from_ref(&target), generation, None)
        .unwrap_err();
    assert!(error.contains("stopped"), "{error}");
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        !started.exists(),
        "a queued request started Python after the host stopped"
    );
}

#[test]
fn activation_is_not_skipped_when_the_extension_file_is_gone() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let extension = dir.path().join("nautilus-gone.py");
    std::fs::write(
        &extension,
        r#"
import os
from gi.repository import Nautilus, GObject

class Gone(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Gone::item", label="Gone")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write("ran\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    std::fs::remove_file(extension).unwrap();
    host.activate(&items[0], &ask)
        .expect("the running host still gets the action");
    wait_for_text(
        &dir.path().join("marker"),
        "ran\n",
        "the cached item did not activate in the running host",
    );
    host.stop();
    let error = host.activate(&items[0], &ask).unwrap_err();
    assert!(error.contains("not running"), "{error}");
}
