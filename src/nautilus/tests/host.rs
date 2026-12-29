use super::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

mod lifecycle;

/// A host over an extension folder, as the window builds one from the standard folders.
fn host(dirs: &[PathBuf]) -> Host {
    Host::new(dirs.to_vec())
}

/// Waits for an activation callback's marker to hold the whole expected text.
fn await_marker(path: &std::path::Path, want: &str) {
    let started = std::time::Instant::now();
    loop {
        if std::fs::read_to_string(path).is_ok_and(|text| text == want) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the marker did not say {want:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn extension() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-test.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Test(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        files = args[-1]
        item = Nautilus.MenuItem(name="Test::hello", label="Hello " + files[0].get_name())
        item.connect("activate", self.activate)
        return [item]

    def get_background_items(self, *args):
        folder = args[-1]
        return [Nautilus.MenuItem(name="Test::here", label="Work here " + folder.get_name())]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "a") as handle:
            handle.write(item.get_name() + "\n")
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("nautilus-broken.py"),
        "raise RuntimeError('needs Nautilus running')\n",
    )
    .unwrap();
    dir
}

/// An extension that also implements the providers Sheath does not render, plus one
/// item in each state a menu can put an item in.
fn states() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
                dir.path().join("nautilus-states.py"),
                r#"
from gi.repository import Nautilus, GObject

class States(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items_full(self, provider, files):
        shown = Nautilus.MenuItem(name="States::shown", label="Shown " + files[0].get_name())
        hidden = Nautilus.MenuItem(name="States::hidden", label="Hidden")
        hidden.set_visible(False)
        disabled = Nautilus.MenuItem(name="States::disabled", label="Disabled")
        disabled.set_sensitive(False)
        return [shown, hidden, disabled]

class Mixed(GObject.GObject, Nautilus.InfoProvider, Nautilus.ColumnProvider, Nautilus.PropertiesModelProvider):
    def update_file_info(self, file):
        file.add_string_attribute("state", "ready")

    def get_columns(self):
        return [Nautilus.Column(name="Mixed::state", attribute="state", label="State")]

    def get_models(self, files):
        return [Nautilus.PropertiesModel(title="Mixed", model=[])]
"#,
            )
            .unwrap();
    dir
}

#[test]
fn mixed_providers_load_and_a_menu_item_keeps_its_state() {
    if python().is_none() {
        return;
    }
    let dir = states();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let items = host(&[dir.path().to_path_buf()])
        .files(std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(items.len(), 2, "hidden items are not offered: {items:?}");
    assert_eq!(items[0].name, "States::shown", "the _full method is used");
    assert_eq!(items[0].label, "Shown notes.txt");
    assert!(items[0].sensitive);
    assert_eq!(items[1].name, "States::disabled");
    assert!(!items[1].sensitive, "a disabled item stays disabled");
}

fn info_extension() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
                dir.path().join("nautilus-info.py"),
                r#"
from gi.repository import Nautilus, GObject

class Info(GObject.GObject, Nautilus.InfoProvider, Nautilus.ColumnProvider, Nautilus.MenuProvider):
    def update_file_info(self, file):
        file.add_string_attribute("state", "ready")

    def get_columns(self):
        return [Nautilus.Column(name="Info::state", attribute="state", label="State")]

    def get_file_items(self, files):
        return [Nautilus.MenuItem(name="Info::state", label="State: " + files[0].get_string_attribute("state"))]
"#,
            )
            .unwrap();
    dir
}

fn info_activation() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-info-activate.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class InfoActivate(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def __init__(self):
        self.files = []
        self.updates = 0

    def update_file_info(self, file):
        self.updates += 1
        file.add_string_attribute("state", "activated" if self.updates > 1 else "listed")

    def get_file_items(self, files):
        self.files = files
        item = Nautilus.MenuItem(
            name="InfoActivate::state",
            label="State: " + files[0].get_string_attribute("state"),
        )
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write(self.files[0].get_string_attribute("state") + "\n")
"#,
    )
    .unwrap();
    dir
}

fn helper_activation() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus_helper.py"),
        "VALUE = \"helper\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("nautilus-info-source.py"),
        r#"
from gi.repository import Nautilus, GObject

class Source(GObject.GObject, Nautilus.InfoProvider):
    def update_file_info(self, file):
        file.add_string_attribute("state", "from-other")
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("nautilus-menu.py"),
        r#"
import os
from gi.repository import Nautilus, GObject
import nautilus_helper

class Menu(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.files = []

    def get_file_items(self, files):
        self.files = files
        item = Nautilus.MenuItem(
            name="Helper::item",
            label="State: "
            + files[0].get_string_attribute("state")
            + " "
            + nautilus_helper.VALUE,
        )
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        marker = os.path.join(os.path.dirname(__file__), "marker")
        with open(marker, "w") as handle:
            handle.write(
                self.files[0].get_string_attribute("state")
                + " "
                + nautilus_helper.VALUE
                + "\n"
            )
"#,
    )
    .unwrap();
    dir
}

/// An info provider that answers from another thread and imports a helper module beside
/// it, as nautilus-python lets an extension do.
fn asynchronous() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("nautilus_helper.py"), "STATE = \"later\"\n").unwrap();
    std::fs::write(
        dir.path().join("nautilus-async.py"),
        r#"
import threading
import time
from gi.repository import Nautilus, GObject
import nautilus_helper

class Async(GObject.GObject, Nautilus.InfoProvider, Nautilus.ColumnProvider, Nautilus.MenuProvider):
    def update_file_info_full(self, provider, handle, closure, file):
        threading.Thread(
            target=self.finish, args=(provider, handle, closure, file), daemon=True
        ).start()
        return Nautilus.OperationResult.IN_PROGRESS

    def finish(self, provider, handle, closure, file):
        time.sleep(0.05)
        file.add_string_attribute("state", nautilus_helper.STATE)
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.COMPLETE
        )

    def get_columns(self):
        return [Nautilus.Column(name="Async::state", attribute="state", label="State")]

    def get_file_items(self, files):
        return [Nautilus.MenuItem(
            name="Async::state",
            label="State: " + files[0].get_string_attribute("state"),
        )]
"#,
    )
    .unwrap();
    dir
}

fn nested() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-nested.py"),
        r#"
from gi.repository import Nautilus, GObject

class Nested(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, files):
        submenu = Nautilus.Menu(name="Nested::more", label="More")
        submenu.append_item(Nautilus.MenuItem(name="Nested::child", label="Child"))
        parent = Nautilus.MenuItem(name="Nested::parent", label="More")
        parent.set_submenu(submenu)
        return [parent]
"#,
    )
    .unwrap();
    dir
}

fn live() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-live.py"),
        r#"
import os
import threading
import time
from gi.repository import Nautilus, GObject

state = {"label": "Before"}
trigger = os.path.join(os.path.dirname(__file__), "trigger")

class Live(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.started = False

    def get_file_items(self, files):
        if not self.started:
            self.started = True
            threading.Thread(target=self.change, daemon=True).start()
        return [Nautilus.MenuItem(name="Live::item", label=state["label"])]

    def change(self):
        while not os.path.exists(trigger):
            time.sleep(0.01)
        state["label"] = "After"
        self.emit_items_updated_signal()
"#,
    )
    .unwrap();
    dir
}

#[test]
fn a_signal_re_lists_the_open_menu_from_the_same_instances() {
    if python().is_none() {
        return;
    }
    let dir = live();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Arc::new(Host::new(vec![dir.path().to_path_buf()]));
    let mut menu = Menu::with(host.clone());
    menu.scripts = None;
    menu.open_files(std::slice::from_ref(&target), dir.path());
    land(&mut menu);
    assert_eq!(menu.items()[0].label, "Before");

    std::fs::write(dir.path().join("trigger"), "").unwrap();
    let started = std::time::Instant::now();
    let mut signalled = false;
    while started.elapsed() < Duration::from_secs(2) {
        if host.take_update() {
            signalled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(signalled, "the extension's signal reaches the window");

    menu.refresh();
    menu.open_files(std::slice::from_ref(&target), dir.path());
    land(&mut menu);
    assert_eq!(
        menu.items()[0].label,
        "After",
        "the re-listing reads the extension instance that changed"
    );
}

#[test]
fn info_providers_fill_attributes_for_menus_and_columns() {
    if python().is_none() {
        return;
    }
    let dir = info_extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let dirs = [dir.path().to_path_buf()];

    let items = host(&dirs).files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(
        items[0].label, "State: ready",
        "the menu item sees the attribute its InfoProvider set"
    );

    let columns = host(&dirs).columns().unwrap();
    assert_eq!(columns.len(), 1);
    assert_eq!(columns[0].label, "State");
    assert_eq!(columns[0].attribute, "state");

    let values = host(&dirs)
        .attributes(&["state".to_owned()], std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(
        values
            .get(&target)
            .and_then(|attributes| attributes.get("state"))
            .map(String::as_str),
        Some("ready")
    );
}

#[test]
fn activating_an_item_updates_info_providers_first() {
    if python().is_none() {
        return;
    }
    let dir = info_activation();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let marker = dir.path().join("marker");

    let host = host(&[dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host activates the item");
    await_marker(&marker, "activated\n");
}

#[test]
fn activating_an_item_imports_a_helper_and_runs_other_info_providers() {
    if python().is_none() {
        return;
    }
    let dir = helper_activation();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let marker = dir.path().join("marker");

    let host = host(&[dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "State: from-other helper");
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host activates the item");
    await_marker(&marker, "from-other helper\n");
}

#[test]
fn an_async_info_provider_fills_columns_and_menus_after_completion() {
    if python().is_none() {
        return;
    }
    let dir = asynchronous();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let dirs = [dir.path().to_path_buf()];

    let items = host(&dirs).files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(
        items[0].label, "State: later",
        "the menu waits for the update, and a sibling module import works"
    );

    let columns = host(&dirs).columns().unwrap();
    assert_eq!(columns.len(), 1);
    assert_eq!(columns[0].attribute, "state");

    let values = host(&dirs)
        .attributes(&["state".to_owned()], std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(
        values
            .get(&target)
            .and_then(|attributes| attributes.get("state"))
            .map(String::as_str),
        Some("later"),
        "the attribute an async InfoProvider set is read after its completion"
    );
}

#[test]
fn a_submenu_stays_a_submenu() {
    if python().is_none() {
        return;
    }
    let dir = nested();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let items = host(&[dir.path().to_path_buf()])
        .files(std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "More");
    assert_eq!(items[0].children.len(), 1);
    assert_eq!(items[0].children[0].label, "Child");
    assert_eq!(
        items[0].children[0].index, 1,
        "a child is addressable like any other item"
    );
}

#[test]
fn the_host_lists_a_python_extensions_items_and_skips_a_broken_one() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();

    let items = host(&[dir.path().to_path_buf()])
        .files(std::slice::from_ref(&target))
        .unwrap();
    assert_eq!(
        items.len(),
        1,
        "one item, and the broken extension is skipped: {items:?}"
    );
    assert_eq!(items[0].label, "Hello notes.txt");
    assert_eq!(items[0].name, "Test::hello");
    assert!(items[0].extension.ends_with("nautilus-test.py"));

    let items = host(&[dir.path().to_path_buf()])
        .background(dir.path())
        .unwrap();
    assert_eq!(items.len(), 1);
    assert!(
        items[0].label.starts_with("Work here "),
        "a background item names the folder: {items:?}"
    );
}

#[test]
fn activating_an_item_runs_the_callback_its_extension_connected() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let marker = dir.path().join("marker");

    let host = host(&[dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    let ask = Ask::Files {
        targets: vec![target],
        folder: dir.path().to_path_buf(),
    };
    host.activate(&items[0], &ask)
        .expect("the host activates the item");
    await_marker(&marker, "Test::hello\n");
}

/// Waits for the background request to land, as the window's poll would.
fn land(menu: &mut Menu) {
    for _ in 0..2_000 {
        if let Some(result) = menu.land() {
            result.expect("the host listed the items");
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the host did not answer");
}

#[test]
fn the_menu_caches_preloaded_items_and_never_shows_another_selections() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let notes = dir.path().join("notes.txt");
    let other = dir.path().join("other.txt");
    std::fs::write(&notes, "").unwrap();
    std::fs::write(&other, "").unwrap();

    let mut menu = Menu::at(vec![dir.path().to_path_buf()]);

    // Preloading is what makes the menu open with its items already there.
    menu.preload(std::slice::from_ref(&notes), dir.path());
    land(&mut menu);
    menu.open_files(std::slice::from_ref(&notes), dir.path());
    assert_eq!(menu.items().len(), 1, "the preloaded items show at once");
    assert_eq!(menu.items()[0].label, "Hello notes.txt");

    // Another selection shows nothing while its own items are being listed.
    menu.open_files(std::slice::from_ref(&other), dir.path());
    assert!(
        menu.items().is_empty(),
        "the previous selection's items are not shown"
    );
    land(&mut menu);
    assert_eq!(menu.items()[0].label, "Hello other.txt");

    menu.close();
    assert!(menu.items().is_empty(), "a closed menu shows nothing");
}

#[test]
fn the_folder_menu_gets_the_background_items_from_the_cache() {
    if python().is_none() {
        return;
    }
    let dir = extension();
    let mut menu = Menu::at(vec![dir.path().to_path_buf()]);
    menu.open_folder(dir.path());
    assert!(
        menu.items().is_empty(),
        "opening does not wait for the host"
    );
    land(&mut menu);
    assert_eq!(menu.items().len(), 1);
    assert!(
        menu.items()[0].label.starts_with("Work here "),
        "the extension's background item names the folder"
    );
}
