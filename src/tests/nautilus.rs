use super::helpers::*;
use crate::app::App;
use rune::Runtime;

/// An app whose Nautilus host reads only the given extension folder.
fn nautilus_app(dir: &tempfile::TempDir, extensions: &std::path::Path) -> App {
    let mut app = app(dir);
    let host = crate::nautilus::test_host(vec![extensions.to_path_buf()]);
    app.nautilus_host = host.clone();
    app.nautilus = crate::nautilus::Menu::with(host.clone());
    app.nautilus_columns = crate::nautilus::Columns::with(host.clone());
    app.nautilus_attributes = crate::nautilus::Attributes::with(host);
    app.config.nautilus_extensions = true;
    app
}

/// Polls frames until `ready` holds; the extension host answers on other threads.
fn poll_until(rt: &mut Runtime<App>, what: &str, ready: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    loop {
        rt.frame(0.1);
        if ready(&rt.state) {
            return;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The click handle for one of the menu's drawn top-level items, by preorder index.
fn click_item(app: &App, index: usize) -> crate::nautilus::Click {
    let item = app
        .nautilus
        .items()
        .iter()
        .find(|item| item.index == index)
        .expect("the menu offers the item");
    app.nautilus
        .click(item)
        .expect("the item was drawn for the loaded selection")
}

fn zip_with_readme(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    use std::io::Write as _;
    let path = dir.join(name);
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    writer
        .start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"hello").unwrap();
    writer.finish().unwrap();
    path
}

#[test]
fn a_picker_never_starts_or_lists_the_extension_host() {
    if crate::nautilus::python().is_none() {
        return;
    }
    let dir = fixture();
    let extensions = tempfile::tempdir().unwrap();
    let started = extensions.path().join("started");
    std::fs::write(
        extensions.path().join("nautilus-picker.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

open(os.path.join(os.path.dirname(__file__), "started"), "w").close()

class Picker(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Picker::item", label="Picker")]
"#,
    )
    .unwrap();
    let mut app = nautilus_app(&dir, extensions.path());
    app.pick = Some(crate::app::pick::Pick::new(
        &crate::app::pick::parse(&["--pick".to_owned()])
            .unwrap()
            .unwrap(),
    ));
    let mut rt = runtime(app);
    for _ in 0..4 {
        rt.frame(0.1);
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(
        !started.exists(),
        "a picker must not start the extension host"
    );
    assert!(
        rt.state.nautilus.items().is_empty(),
        "a picker shows no extension items"
    );

    rt.state.pick = None;
    poll_until(&mut rt, "the host did not start outside a picker", |_| {
        started.exists()
    });
    rt.state.nautilus_host.stop();
}

#[test]
fn entering_an_archive_keeps_an_accepted_activation_outcome() {
    if crate::nautilus::python().is_none() {
        return;
    }
    let dir = fixture();
    let extensions = tempfile::tempdir().unwrap();
    std::fs::write(
        extensions.path().join("nautilus-archive.py"),
        r#"
from gi.repository import Nautilus, GObject

class Archive(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Archive::plain", label="Plain")]
"#,
    )
    .unwrap();
    let archive = zip_with_readme(dir.path(), "bundle.zip");
    let app = nautilus_app(&dir, extensions.path());
    let mut rt = runtime(app);
    rt.frame(0.0);
    right_click(&mut rt, "f:notes.md");
    poll_until(&mut rt, "the extension menu did not list", |state| {
        state
            .nautilus
            .items()
            .first()
            .is_some_and(|item| item.label == "Plain")
    });
    let click = click_item(&rt.state, 0);
    rt.state.activate_nautilus(click);
    rt.state.open_archive(archive);
    assert!(rt.state.in_archive(), "the archive is open");
    poll_until(
        &mut rt,
        "the accepted activation outcome did not land in the archive",
        |state| {
            state.in_archive()
                && state.nautilus.items().is_empty()
                && state
                    .notices
                    .entries()
                    .iter()
                    .any(|entry| entry.options.detail.contains("no callback"))
        },
    );
    rt.state.nautilus_host.stop();
}

#[test]
fn a_callback_notice_and_an_activation_failure_keep_separate_toasts() {
    if crate::nautilus::python().is_none() {
        return;
    }
    let dir = fixture();
    let extensions = tempfile::tempdir().unwrap();
    std::fs::write(
        extensions.path().join("nautilus-both.py"),
        r#"
from gi.repository import Nautilus, GObject

class Both(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        failing = Nautilus.MenuItem(name="Both::fail", label="Fail")
        failing.connect("activate", self.activate)
        plain = Nautilus.MenuItem(name="Both::plain", label="Plain")
        return [failing, plain]

    def activate(self, item):
        raise RuntimeError("activation boom")
"#,
    )
    .unwrap();
    let app = nautilus_app(&dir, extensions.path());
    let mut rt = runtime(app);
    rt.frame(0.0);
    right_click(&mut rt, "f:notes.md");
    poll_until(&mut rt, "the extension menu did not list", |state| {
        state.nautilus.items().len() == 2
    });
    let indices: Vec<usize> = rt
        .state
        .nautilus
        .items()
        .iter()
        .map(|item| item.index)
        .collect();
    for index in indices {
        let click = click_item(&rt.state, index);
        rt.state.activate_nautilus(click);
    }
    poll_until(&mut rt, "both notices did not stay", |state| {
        let details: Vec<&str> = state
            .notices
            .entries()
            .iter()
            .map(|entry| entry.options.detail.as_str())
            .collect();
        details
            .iter()
            .any(|detail| detail.contains("activation boom"))
            && details.iter().any(|detail| detail.contains("no callback"))
    });
    rt.state.nautilus_host.stop();
}

#[test]
fn entering_an_archive_keeps_a_host_notice_from_an_accepted_callback() {
    if crate::nautilus::python().is_none() {
        return;
    }
    let dir = fixture();
    let extensions = tempfile::tempdir().unwrap();
    let started = extensions.path().join("started");
    let release = extensions.path().join("release");
    std::fs::write(
        extensions.path().join("nautilus-notice.py"),
        r#"
import os
import time
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Notice(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        item = Nautilus.MenuItem(name="Notice::fail", label="Fail")
        item.connect("activate", self.activate)
        return [item]

    def activate(self, item):
        open(os.path.join(here, "started"), "w").close()
        while not os.path.exists(os.path.join(here, "release")):
            time.sleep(0.01)
        raise RuntimeError("archive boom")
"#,
    )
    .unwrap();
    let archive = zip_with_readme(dir.path(), "bundle.zip");
    let app = nautilus_app(&dir, extensions.path());
    let mut rt = runtime(app);
    rt.frame(0.0);
    right_click(&mut rt, "f:notes.md");
    poll_until(&mut rt, "the extension menu did not list", |state| {
        state
            .nautilus
            .items()
            .first()
            .is_some_and(|item| item.label == "Fail")
    });
    let click = click_item(&rt.state, 0);
    rt.state.activate_nautilus(click);
    poll_until(&mut rt, "the accepted callback did not start", |_| {
        started.exists()
    });
    rt.state.open_archive(archive);
    assert!(rt.state.in_archive(), "the archive is open");
    std::fs::write(&release, "").unwrap();
    poll_until(
        &mut rt,
        "the host notice did not land in the archive",
        |state| {
            state.in_archive()
                && state.nautilus.items().is_empty()
                && state
                    .notices
                    .entries()
                    .iter()
                    .any(|entry| entry.options.detail.contains("archive boom"))
        },
    );
    rt.state.nautilus_host.stop();
}

fn labels(rt: &Runtime<App>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| e.path.contains("row-menu"))
        .filter_map(|e| e.text)
        .collect()
}

#[test]
fn clicking_extension_submenus_opens_them_and_reaches_a_nested_item() {
    if crate::nautilus::python().is_none() {
        return;
    }
    let dir = fixture();
    let extensions = tempfile::tempdir().unwrap();
    let activated = extensions.path().join("activated");
    std::fs::write(
        extensions.path().join("nautilus-submenu.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

here = os.path.dirname(os.path.abspath(__file__))

class Submenus(GObject.GObject, Nautilus.MenuProvider):
    def record(self, item):
        with open(os.path.join(here, "activated"), "w", encoding="utf-8") as log:
            log.write(item.get_label())

    def get_file_items(self, *args):
        parent = Nautilus.MenuItem(name="Sub::parent", label="Demo Extras")
        menu = Nautilus.Menu(name="Sub::menu", label="Demo Extras")
        first = Nautilus.MenuItem(name="Sub::first", label="First Action")
        menu.append_item(first)
        more = Nautilus.MenuItem(name="Sub::more", label="More Actions")
        nested = Nautilus.Menu(name="Sub::nested", label="More Actions")
        deep = Nautilus.MenuItem(name="Sub::deep", label="Deep Action")
        deep.connect("activate", self.record)
        nested.append_item(deep)
        more.set_submenu(nested)
        menu.append_item(more)
        parent.set_submenu(menu)
        return [parent]
"#,
    )
    .unwrap();
    let app = nautilus_app(&dir, extensions.path());
    let mut rt = runtime(app);
    rt.frame(0.0);
    right_click(&mut rt, "f:notes.md");
    poll_until(
        &mut rt,
        "the extension submenu item did not list",
        |state| {
            state
                .nautilus
                .items()
                .iter()
                .any(|item| item.label == "Demo Extras" && !item.children.is_empty())
        },
    );
    rt.frame(0.1);
    assert!(!labels(&rt).contains(&"First Action".to_owned()));

    click_menu_label(&mut rt, "Demo Extras");
    let shown = labels(&rt);
    assert!(
        shown.iter().any(|label| label == "First Action"),
        "the submenu opens on click: {shown:?}"
    );
    assert!(shown.iter().any(|label| label == "More Actions"));
    assert!(
        !shown.iter().any(|label| label == "Deep Action"),
        "the nested submenu starts closed"
    );

    click_menu_label(&mut rt, "More Actions");
    let shown = labels(&rt);
    assert!(
        shown.iter().any(|label| label == "Deep Action"),
        "the nested submenu opens on click: {shown:?}"
    );

    click_menu_label(&mut rt, "Deep Action");
    assert!(rt.state.menu.is_none(), "picking the leaf closes the menu");
    assert!(labels(&rt).is_empty(), "closing the menu clears its items");
    poll_until(&mut rt, "the nested leaf did not activate", |_| {
        std::fs::read_to_string(&activated).ok().as_deref() == Some("Deep Action")
    });

    right_click(&mut rt, "f:notes.md");
    rt.frame(0.1);
    assert!(
        !labels(&rt).contains(&"First Action".to_owned()),
        "a reopened menu starts with its submenus closed"
    );
    rt.state.nautilus_host.stop();
}
