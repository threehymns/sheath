use super::*;

#[test]
fn a_timeout_finishes_an_accepted_callback_before_exiting_on_eof() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-slow-list.py"),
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
            time.sleep(3.2)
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
        "EOF ended the host before the accepted callback finished",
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
fn a_callback_is_not_started_once_stdin_reached_eof() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-late-start.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

class Late(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info(self, file):
        self.updates += 1
        if self.updates > 1:
            time.sleep(3.4)
        file.add_string_attribute("state", "ready")

    def get_file_items(self, files):
        item = Nautilus.MenuItem(name="Late::item", label="Late")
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
    assert_eq!(items.len(), 1);
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    let error = host.activate(&items[0], &ask).unwrap_err();
    assert!(error.contains("took too long"), "{error}");
    assert!(error.contains("may still be running"), "{error}");
    std::thread::sleep(Duration::from_millis(900));
    assert!(
        !dir.path().join("marker").exists(),
        "the timed-out action started after stdin reached EOF"
    );
}

#[test]
fn every_offered_item_within_the_action_limit_stays_callable() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-many-items.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Many(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        items = []
        for number in range(1025):
            item = Nautilus.MenuItem(name="Many::%d" % number, label="Item %d" % number)
            item.connect("activate", self.activate, number)
            items.append(item)
        return items

    def activate(self, item, number):
        marker = os.path.join(os.path.dirname(__file__), "marker-%d" % number)
        with open(marker, "w") as handle:
            handle.write("ran\n")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(
        items.len(),
        1024,
        "rows beyond the action table's limit are withheld"
    );
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the first offered item activates");
    host.activate(&items[1023], &ask)
        .expect("the last offered item activates");
    wait_for_text(
        &dir.path().join("marker-0"),
        "ran\n",
        "the first item's callback did not run",
    );
    wait_for_text(
        &dir.path().join("marker-1023"),
        "ran\n",
        "the last item's callback did not run",
    );
}

#[test]
fn a_submenu_does_not_take_the_last_slot_from_an_ordinary_leaf() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-submenu-limit.py"),
        r#"
from gi.repository import Nautilus, GObject

class Limit(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        items = [
            Nautilus.MenuItem(name="Limit::item%d" % number, label="Item %d" % number)
            for number in range(1023)
        ]
        submenu = Nautilus.Menu(name="Limit::more", label="More")
        submenu.append_item(Nautilus.MenuItem(name="Limit::child", label="Child"))
        parent = Nautilus.MenuItem(name="Limit::parent", label="Submenu")
        parent.set_submenu(submenu)
        items.extend([parent, Nautilus.MenuItem(name="Limit::last", label="Last")])
        return items
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1024);
    assert_eq!(
        items.last().map(|item| item.label.as_str()),
        Some("Last"),
        "the ordinary leaf uses the final slot"
    );
    assert!(
        items.iter().all(|item| item.label != "Submenu"),
        "a submenu that cannot fit its first leaf is omitted"
    );
}

#[test]
fn a_failed_scoped_thread_start_does_not_double_count_the_retry() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-retry-thread.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Retry(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed > 1:
            time.sleep(3.2)
        item = Nautilus.MenuItem(name="Retry::item", label="Retry")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        real = threading._start_new_thread
        failed = [False]

        def fail_once(*args):
            if not failed[0]:
                failed[0] = True
                raise RuntimeError("native start refused")
            return real(*args)

        threading._start_new_thread = fail_once
        child = threading.Thread(target=self.finish, daemon=True)
        try:
            child.start()
        except RuntimeError:
            pass
        finally:
            threading._start_new_thread = real
        child.start()
        child.join()
        marker = os.path.join(here, "marker")
        with open(marker, "w") as handle:
            handle.write("parent\n")

    def finish(self):
        time.sleep(4.0)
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
        "parent\n",
        "the retried child thread took the parent callback's active count",
    );
}

#[test]
fn a_timeout_keeps_a_child_thread_of_an_accepted_callback_alive() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-child-thread.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

class Child(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.listed = 0

    def get_file_items(self, *args):
        self.listed += 1
        if self.listed > 1:
            time.sleep(3.2)
        item = Nautilus.MenuItem(name="Child::item", label="Child")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        threading.Thread(target=self.finish, daemon=True).start()

    def finish(self):
        time.sleep(4.0)
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write("child\n")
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
        "child\n",
        "EOF ended the host before the callback's child thread finished",
    );
}
