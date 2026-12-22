use super::*;

#[test]
fn extension_stdout_cannot_break_the_request_protocol() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-noisy.py"),
        r#"
print("end")
print("noise\twith\ttabs")
from gi.repository import Nautilus, GObject

class Noisy(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        print("end")
        print("Tricked\t0\tforged\tForged\t1")
        return [Nautilus.MenuItem(name="Noisy::real", label="Real")]

    def get_background_items(self, *args):
        print("end")
        return [Nautilus.MenuItem(name="Noisy::folder", label="Folder")]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1, "only the real item is parsed: {items:?}");
    assert_eq!(items[0].name, "Noisy::real");
    assert_eq!(items[0].label, "Real");
    let folders = host.background(dir.path()).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name, "Noisy::folder");
    assert_eq!(folders[0].label, "Folder");
}

#[test]
fn attribute_and_menu_paths_keep_their_exact_bytes() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let extension = dir.path().join("nautilus\tweird .py");
    std::fs::write(
        &extension,
        r#"
from gi.repository import Nautilus, GObject

class Exact(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def update_file_info(self, file):
        file.add_string_attribute("state", "seen")

    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Exact::item", label="Exact")]
"#,
    )
    .unwrap();
    let tabbed = dir.path().join("tab\tname\nline ");
    std::fs::write(&tabbed, "").unwrap();
    let raw = dir
        .path()
        .join(OsString::from_vec(b"raw-\xff.txt".to_vec()));
    std::fs::write(&raw, "").unwrap();
    let dotted = dir.path().join(".").join("tab\tname\nline ");

    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&tabbed)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].extension, extension,
        "the extension path keeps its tab and trailing space"
    );

    let paths = vec![tabbed.clone(), raw.clone(), dotted];
    let values = host.attributes(&["state".to_owned()], &paths).unwrap();
    for path in &paths {
        assert_eq!(
            values
                .get(path)
                .and_then(|attributes| attributes.get("state"))
                .map(String::as_str),
            Some("seen"),
            "attribute row for {path:?}"
        );
    }
}

#[test]
fn async_updates_for_every_row_start_together() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-many.py"),
        r#"
import threading
import time
from gi.repository import Nautilus, GObject

class Many(GObject.GObject, Nautilus.InfoProvider):
    def update_file_info_full(self, provider, handle, closure, file):
        threading.Thread(
            target=self.finish, args=(provider, handle, closure, file), daemon=True
        ).start()
        return Nautilus.OperationResult.IN_PROGRESS

    def finish(self, provider, handle, closure, file):
        time.sleep(0.1)
        file.add_string_attribute("state", "done")
        Nautilus.info_provider_update_complete_invoke(
            closure, provider, handle, Nautilus.OperationResult.COMPLETE
        )
"#,
    )
    .unwrap();
    let mut paths = Vec::new();
    for index in 0..30 {
        let path = dir.path().join(format!("file-{index}.txt"));
        std::fs::write(&path, "").unwrap();
        paths.push(path);
    }
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let values = host.attributes(&["state".to_owned()], &paths).unwrap();
    assert_eq!(values.len(), paths.len(), "every row got its update");
    for path in &paths {
        assert_eq!(
            values
                .get(path)
                .and_then(|attributes| attributes.get("state"))
                .map(String::as_str),
            Some("done"),
            "attribute for {path:?}"
        );
    }
}

#[test]
fn odd_names_display_text_and_uris_survive_the_protocol() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-odd.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

class Odd(GObject.GObject, Nautilus.MenuProvider, Nautilus.ColumnProvider):
    def get_columns(self):
        return [Nautilus.Column(name="Odd\tcol", attribute="state", label="State")]

    def get_file_items(self, files):
        file = files[0]
        assert file.get_uri().startswith("file://")
        assert file.get_location().get_uri().startswith("file://")
        assert file.get_parent_uri().startswith("file://")
        items = []
        for name, label, which in (
            ("Odd\tname", "Tab", "tab"),
            ("Odd name", "Space", "space"),
            ("   ", "Blank", "blank"),
        ):
            item = Nautilus.MenuItem(name=name, label=label)
            item.connect("activate", self.activate, which)
            items.append(item)
        shown = Nautilus.MenuItem(name="Odd::display", label=file.get_name())
        shown.connect("activate", self.activate, "display")
        items.append(shown)
        raw = Nautilus.MenuItem(name=file.get_name(), label="Raw")
        raw.connect("activate", self.activate, "raw")
        items.append(raw)
        return items

    def activate(self, item, which):
        path = os.path.join(os.path.dirname(__file__), "marker-" + which)
        with open(path, "w") as handle:
            handle.write("raw-ok" if which == "raw" else item.get_name())
"#,
    )
    .unwrap();
    let raw = dir
        .path()
        .join(OsString::from_vec(b"raw-\xff.txt".to_vec()));
    std::fs::write(&raw, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&raw)).unwrap();
    assert_eq!(items.len(), 5, "every odd item is offered: {items:?}");
    assert_eq!(items[0].name, "Odd\tname");
    assert_eq!(items[1].name, "Odd name");
    assert_eq!(items[2].name, "   ");
    assert!(
        !items[3].label.is_empty(),
        "a non-UTF-8 name still displays"
    );
    assert_eq!(items[4].name_bytes, b"raw-\xff.txt", "the raw name is kept");
    let columns = host.columns().unwrap();
    assert_eq!(columns[0].name, "Odd\tcol");
    assert_eq!(columns[0].label, "State");
    let ask = Ask::Files {
        targets: vec![raw],
        folder: dir.path().to_path_buf(),
    };
    for (index, which, want) in [
        (0, "tab", "Odd\tname"),
        (1, "space", "Odd name"),
        (2, "blank", "   "),
        (4, "raw", "raw-ok"),
    ] {
        host.activate(&items[index], &ask)
            .expect("the offered item activates");
        let marker = dir.path().join(format!("marker-{which}"));
        let started = std::time::Instant::now();
        loop {
            if std::fs::read_to_string(&marker).is_ok_and(|text| text == want) {
                break;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "the {which} item did not activate"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[test]
fn parent_accessors_stop_at_the_root_and_keep_tmp_parent() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-parent.py"),
        r#"
from gi.repository import Nautilus, GObject

class Parent(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, files):
        file = files[0]
        location = file.get_location()
        info = file.get_parent_info()
        upper = file.get_parent_location()
        parts = [
            location.get_parent().get_path() if location.get_parent() else "none",
            info.get_location().get_path() if info else "none",
            upper.get_path() if upper else "none",
            file.get_parent_uri() or "none",
        ]
        return [Nautilus.MenuItem(name="Parent::item", label="|".join(parts))]
"#,
    )
    .unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let root = host.files(&[PathBuf::from("/")]).unwrap();
    assert_eq!(root[0].label, "none|none|none|none");
    let tmp = host.files(&[PathBuf::from("/tmp")]).unwrap();
    assert_eq!(tmp[0].label, "/|/|/|file:///");
}

#[test]
fn a_failing_provider_is_skipped_and_later_providers_still_run() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("nautilus-failing.py"),
        r#"
from gi.repository import Nautilus, GObject

class FailingMenu(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        yield Nautilus.MenuItem(name="Fail::yielded", label="Yielded")
        raise RuntimeError("menu consume failed")

class ExplodingItem(Nautilus.MenuItem):
    def get_visible(self):
        raise RuntimeError("walk failed")

class ExplodingName(Nautilus.MenuItem):
    def get_name(self):
        raise RuntimeError("name failed")

class WalkFails(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [ExplodingItem(name="Walk::bad", label="Bad")]

    def get_background_items(self, *args):
        return [ExplodingName(name="Name::bad", label="Bad")]

class GoodMenu(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Good::item", label="Good")]

    def get_background_items(self, *args):
        return [Nautilus.MenuItem(name="Good::folder", label="Good folder")]

class FailingColumns(GObject.GObject, Nautilus.ColumnProvider):
    def get_columns(self):
        yield Nautilus.Column(name="Fail::one", attribute="one", label="One")
        raise RuntimeError("column consume failed")

class BrokenColumn:
    def get_name(self):
        raise RuntimeError("column fields failed")

class ExplodingColumns(GObject.GObject, Nautilus.ColumnProvider):
    def get_columns(self):
        return [BrokenColumn()]

class GoodColumns(GObject.GObject, Nautilus.ColumnProvider):
    def get_columns(self):
        return [Nautilus.Column(name="Good::two", attribute="two", label="Two")]
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);

    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(
        items.len(),
        1,
        "only the good provider's item is kept: {items:?}"
    );
    assert_eq!(items[0].name, "Good::item");
    let folders = host.background(dir.path()).unwrap();
    assert_eq!(folders.len(), 1, "the good background provider stays");
    assert_eq!(folders[0].name, "Good::folder");

    let columns = host.columns().unwrap();
    let labels: Vec<&str> = columns.iter().map(|column| column.label.as_str()).collect();
    assert_eq!(labels, ["One", "Two"]);
}

#[test]
fn activation_refreshes_offered_file_attributes_from_scratch() {
    if python().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let seen = dir.path().join("seen");
    std::fs::write(&source, "").unwrap();
    std::fs::write(
        dir.path().join("nautilus-refresh.py"),
        r#"
import os
from gi.repository import Nautilus, GObject

here = os.path.dirname(__file__)

class Refresh(GObject.GObject, Nautilus.InfoProvider, Nautilus.MenuProvider):
    def update_file_info(self, file):
        if os.path.exists(os.path.join(here, "source")):
            file.add_string_attribute("state", "present")

    def get_file_items(self, files):
        item = Nautilus.MenuItem(name="Refresh::item", label="Refresh")
        item.connect("activate", self.activate, files[0])
        return [item]

    def activate(self, item, file):
        temp = os.path.join(here, "seen.tmp")
        with open(temp, "w") as handle:
            handle.write("state=" + file.get_string_attribute("state"))
        os.replace(temp, os.path.join(here, "seen"))
"#,
    )
    .unwrap();
    let target = dir.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir.path().to_path_buf()]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    std::fs::remove_file(&source).unwrap();
    host.activate(
        &items[0],
        &Ask::Files {
            targets: vec![target],
            folder: dir.path().to_path_buf(),
        },
    )
    .expect("the host accepts the action");
    let started = std::time::Instant::now();
    while !seen.exists() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "the callback did not run"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        "state=",
        "an attribute the provider no longer sets must be cleared before the refresh"
    );
}

#[test]
fn an_extension_folder_with_a_path_separator_still_loads() {
    if python().is_none() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("ext:with:separators%and é");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("nautilus-colon.py"),
        r#"
from gi.repository import Nautilus, GObject

class Colon(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        return [Nautilus.MenuItem(name="Colon::item", label="Colon")]
"#,
    )
    .unwrap();
    let target = root.path().join("notes.txt");
    std::fs::write(&target, "").unwrap();
    let host = Host::new(vec![dir]);
    let items = host.files(std::slice::from_ref(&target)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "Colon::item");
}

#[test]
fn an_unterminated_request_at_eof_is_discarded() {
    if python().is_none() {
        return;
    }
    use std::io::Write;
    use std::process::Stdio;

    let host = concat!(
        include_str!("../host.py"),
        "\n",
        include_str!("../host_loading.py"),
        "\n",
        include_str!("../host_protocol.py")
    );
    let mut child = std::process::Command::new(python().unwrap())
        .arg("-I")
        .arg("-X")
        .arg("utf8")
        .arg("-c")
        .arg(host)
        .arg("serve")
        .env("SHEATH_NAUTILUS_DIRS", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"columns\ncolumns").unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        text.lines().filter(|line| *line == "end").count(),
        1,
        "only the newline-terminated request was answered: {text}"
    );
    assert!(output.status.success(), "{output:?}");
}
