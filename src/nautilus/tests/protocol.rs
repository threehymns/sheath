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
