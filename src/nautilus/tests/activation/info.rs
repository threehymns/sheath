use super::*;

#[test]
fn a_slow_async_info_provider_blocks_activation() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-slow-info.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class SlowInfo(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info_full(self, provider, handle, closure, file):
        self.updates += 1
        update = self.updates
        file.add_string_attribute("state", "partial-%d" % update)
        threading.Thread(
            target=self.finish,
            args=(provider, handle, closure, file, update),
            daemon=True,
        ).start()
        return Nautilus.OperationResult.IN_PROGRESS

    def finish(self, provider, handle, closure, file, update):
        if update == 2:
            time.sleep(2.4)
        file.add_string_attribute("state", "complete-%d" % update)
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.COMPLETE
        )
        if update == 2:
            with open(os.path.join(here, "late"), "w") as stream:
                stream.write("done")

    def cancel_update(self, provider, handle):
        with open(os.path.join(here, "canceled"), "w") as stream:
            stream.write("yes")

    def get_file_items(self, files):
        item = Nautilus.MenuItem(
            name="SlowInfo::item",
            label="State: " + files[0].get_string_attribute("state"),
        )
        item.connect("activate", self.activate, files[0])
        return [item]

    def activate(self, item, file):
        with open(os.path.join(here, "marker"), "w") as stream:
            stream.write("ran:" + file.get_string_attribute("state"))
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items[0].label, "State: complete-1");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    let error = host.activate(&items[0], &ask).unwrap_err();
    assert!(
        error.contains("did not finish preparing"),
        "a slow provider refuses the action: {error}"
    );
    wait_for_text(
        &dir.path().join("canceled"),
        "yes",
        "the unfinished update was not canceled",
    );
    assert!(
        !dir.path().join("marker").exists(),
        "the action started before its attributes were complete"
    );
    wait_for_text(
        &dir.path().join("late"),
        "done",
        "the canceled provider did not finish late",
    );
    assert!(
        !dir.path().join("marker").exists(),
        "the refused action started after the canceled provider finished"
    );
    host.activate(&items[0], &ask)
        .expect("the next action is accepted");
    wait_for_text(
        &dir.path().join("marker"),
        "ran:complete-3",
        "the late completion contaminated the next action's attributes",
    );
}

#[test]
fn overlapping_actions_keep_their_own_file_attributes() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-overlap.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

def write(name, text):
    with open(os.path.join(here, name), "w") as stream:
        stream.write(text)

class Overlap(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info(self, file):
        self.updates += 1
        file.add_string_attribute("state", "v%d" % self.updates)

    def get_file_items(self, files):
        first = Nautilus.MenuItem(
            name="Overlap::first",
            label="First " + files[0].get_string_attribute("state"),
        )
        first.connect("activate", self.first, files[0])
        second = Nautilus.MenuItem(
            name="Overlap::second",
            label="Second " + files[0].get_string_attribute("state"),
        )
        second.connect("activate", self.second, files[0])
        return [first, second]

    def first(self, item, file):
        before = file.get_string_attribute("state")
        write("first-started", before)
        threading.Thread(
            target=self.finish_first, args=(file, before), daemon=True
        ).start()

    def finish_first(self, file, before):
        deadline = time.monotonic() + 2.0
        while not os.path.exists(os.path.join(here, "second-done")):
            if time.monotonic() > deadline:
                break
            time.sleep(0.005)
        after = file.get_string_attribute("state")
        write("first-seen", "before=%s after=%s" % (before, after))

    def second(self, item, file):
        write("second-seen", file.get_string_attribute("state"))
        write("second-done", "yes")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].label, "First v1");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the first action is accepted");
    wait_for_text(
        &dir.path().join("first-started"),
        "v2",
        "the first action did not start with its refreshed attributes",
    );
    host.activate(&items[1], &ask)
        .expect("the second action is accepted");
    wait_for_text(
        &dir.path().join("second-seen"),
        "v3",
        "the second action did not get its own refreshed attributes",
    );
    wait_for_text(
        &dir.path().join("first-seen"),
        "before=v2 after=v2",
        "the overlapping action lost its attributes",
    );
}

#[test]
fn a_failed_info_update_blocks_activation_but_still_lists_the_menu() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-failed-info.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Failed(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info_full(self, provider, handle, closure, file):
        self.updates += 1
        file.add_string_attribute("state", "try-%d" % self.updates)
        if self.updates == 1:
            return Nautilus.OperationResult.FAILED
        if self.updates == 2:
            return Nautilus.OperationResult.FAILED
        if self.updates == 3:
            threading.Thread(
                target=self.fail, args=(provider, handle, closure), daemon=True
            ).start()
            return Nautilus.OperationResult.IN_PROGRESS
        raise RuntimeError("broken info provider")

    def fail(self, provider, handle, closure):
        time.sleep(0.05)
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.FAILED
        )

    def get_file_items(self, files):
        item = Nautilus.MenuItem(
            name="Failed::item",
            label="Failed " + files[0].get_string_attribute("state"),
        )
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        with open(os.path.join(here, "marker"), "w") as stream:
            stream.write("ran")
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1, "a failed update still lists the menu");
    assert_eq!(items[0].label, "Failed try-1");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    for attempt in 1..=3 {
        let error = host.activate(&items[0], &ask).unwrap_err();
        assert!(
            error.contains("did not finish preparing"),
            "attempt {attempt} must refuse activation: {error}"
        );
        assert!(
            !dir.path().join("marker").exists(),
            "attempt {attempt} ran the action"
        );
    }
}

#[test]
fn a_late_async_completion_during_provider_startup_blocks_activation() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-late-startup.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Late(GObject.GObject, Nautilus.InfoProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info_full(self, provider, handle, closure, file):
        self.updates += 1
        if self.updates == 1:
            return Nautilus.OperationResult.COMPLETE
        threading.Thread(
            target=self.finish, args=(provider, handle, closure), daemon=True
        ).start()
        return Nautilus.OperationResult.IN_PROGRESS

    def finish(self, provider, handle, closure):
        time.sleep(2.1)
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.COMPLETE
        )

class SlowSync(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info_full(self, provider, handle, closure, file):
        self.updates += 1
        if self.updates > 1:
            time.sleep(2.3)
        return Nautilus.OperationResult.COMPLETE

    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Late::item", label="Late")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        with open(os.path.join(here, "marker"), "w") as stream:
            stream.write("ran")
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
    assert!(error.contains("did not finish preparing"), "{error}");
    assert!(
        !dir.path().join("marker").exists(),
        "the action started after a late completion"
    );
}

#[test]
fn a_provider_blocking_past_the_deadline_blocks_activation() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-blocking-startup.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Blocking(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.updates = 0

    def update_file_info_full(self, provider, handle, closure, file):
        self.updates += 1
        if self.updates == 1:
            return Nautilus.OperationResult.COMPLETE
        threading.Thread(
            target=self.finish, args=(provider, handle, closure), daemon=True
        ).start()
        time.sleep(2.3)
        return Nautilus.OperationResult.IN_PROGRESS

    def finish(self, provider, handle, closure):
        time.sleep(0.1)
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.COMPLETE
        )

    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Blocking::item", label="Blocking")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        with open(os.path.join(here, "marker"), "w") as stream:
            stream.write("ran")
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
    assert!(error.contains("did not finish preparing"), "{error}");
    assert!(
        !dir.path().join("marker").exists(),
        "the action started after a blocking provider return"
    );
}
