//! The user's Nautilus (GNOME Files) extensions, offered as menu items.
//!
//! A Nautilus extension is a Python module written against libnautilus-extension, normally
//! loaded by nautilus-python inside GNOME Files. Sheath cannot import one into its own process,
//! so the extensions run in a child Python (`host.py`, embedded below) that stands in for
//! nautilus-python and reports the items they would add to a menu. Only Linux has Nautilus,
//! only Python extensions can be hosted (a compiled `.so` needs a Nautilus process), and the
//! feature stays off until the user turns it on.
//!
//! Starting the host costs more than a frame, so the items are listed on a background request
//! for the selection the window is on. A menu that opens then reads what has already landed;
//! it never waits on Python.

use rune::{Latest, Waker};
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

/// The extension host. It is Python because the extensions it loads are Python: it has to
/// import their modules and hand them the Nautilus objects their menu providers expect.
#[cfg(not(target_arch = "wasm32"))]
const HOST: &str = include_str!("nautilus/host.py");

/// How long one listing may take before the host is killed. A menu provider that hangs would
/// hang GNOME Files too, but a file manager's menu should not wait on a buggy extension.
#[cfg(not(target_arch = "wasm32"))]
const TIMEOUT: Duration = Duration::from_secs(3);

/// One menu item an extension offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The extension file the item came from.
    pub extension: PathBuf,
    /// The name the extension gave the item; what `activate` looks it up by.
    pub name: String,
    pub label: String,
    /// Whether the extension left the item enabled. A disabled item is shown but cannot run.
    pub sensitive: bool,
}

/// What the extension host was asked about: the chosen files, or the folder whose background a
/// menu is for. It doubles as the request's key, so an answer shows only for the menu that
/// asked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    Files(Vec<PathBuf>),
    Folder(PathBuf),
}

impl Ask {
    fn targets(&self) -> &[PathBuf] {
        match self {
            Ask::Files(files) => files,
            Ask::Folder(folder) => std::slice::from_ref(folder),
        }
    }

    /// The items this menu would offer, from the host.
    fn run(&self, dirs: &[PathBuf]) -> Result<Vec<Item>, String> {
        match self {
            Ask::Files(files) => file_items_in(dirs, files),
            Ask::Folder(folder) => background_items_in(dirs, folder),
        }
    }
}

/// One host answer, with what it answered, so a late answer cannot label another menu.
struct Answer {
    ask: Ask,
    result: Result<Vec<Item>, String>,
}

/// How long a selection has to hold still before the host is started for it. Arrow-keying down
/// a folder changes the selection every few milliseconds, and one host start per pause is
/// enough to have the menu ready.
const PRELOAD_DELAY: Duration = Duration::from_millis(120);

/// The items the open menu shows, and the background request that fills them.
///
/// Listing an extension's items starts a Python host, so it runs on `Latest` rather than in the
/// frame that opens the menu. The poll asks for the current menu's items every frame; a run of
/// selection changes debounces to one start, and an answer only shows for the menu that asked
/// for it. Opening the menu reads the cache and never waits on the host.
pub struct Menu {
    /// The extension folders, read once: Nautilus reads them at startup too.
    dirs: Vec<PathBuf>,
    items: Vec<Item>,
    /// What `items` are for.
    loaded: Option<Ask>,
    /// The menu on screen, when one is; items show only while this matches `loaded`.
    shown: Option<Ask>,
    jobs: Latest<Answer>,
}

impl Default for Menu {
    fn default() -> Menu {
        Menu::at(dirs())
    }
}

impl Menu {
    fn at(dirs: Vec<PathBuf>) -> Menu {
        Menu {
            dirs,
            items: Vec::new(),
            loaded: None,
            shown: None,
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

    pub fn set_waker(&self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    /// Keeps the items the window is about to offer ready before a menu asks for them. A menu
    /// that is already open asks for what it is showing, so polling cannot pull it away.
    pub fn preload(&mut self, targets: &[PathBuf], folder: &Path) {
        if !supported() {
            self.stop();
            return;
        }
        let ask = match &self.shown {
            Some(shown) => shown.clone(),
            None if targets.is_empty() => Ask::Folder(folder.to_path_buf()),
            None => Ask::Files(targets.to_vec()),
        };
        self.request(ask);
    }

    /// Shows the items for these files in the row menu that is opening.
    pub fn open_files(&mut self, targets: &[PathBuf]) {
        let ask = Ask::Files(targets.to_vec());
        self.shown = Some(ask.clone());
        self.request(ask);
    }

    /// Shows the items that act on this folder in the folder menu that is opening.
    pub fn open_folder(&mut self, folder: &Path) {
        let ask = Ask::Folder(folder.to_path_buf());
        self.shown = Some(ask.clone());
        self.request(ask);
    }

    /// The open menu is gone; its items stay cached for the next one over the same selection.
    pub fn close(&mut self) {
        self.shown = None;
    }

    /// The setting went off, or the folder is an archive: nothing to offer and nothing to ask.
    pub fn stop(&mut self) {
        if self.items.is_empty()
            && self.loaded.is_none()
            && self.shown.is_none()
            && !self.jobs.is_pending()
        {
            return;
        }
        self.jobs.cancel();
        self.items.clear();
        self.loaded = None;
        self.shown = None;
    }

    fn request(&self, ask: Ask) {
        if self.loaded.as_ref() == Some(&ask) {
            return;
        }
        let dirs = self.dirs.clone();
        self.jobs.request_if_changed(&ask, move |ask| Answer {
            result: ask.run(&dirs),
            ask,
        });
    }

    /// The items the open menu offers. Empty while the host is still answering, so a menu never
    /// shows another selection's items.
    pub fn items(&self) -> &[Item] {
        if self.shown.is_some() && self.shown == self.loaded {
            &self.items
        } else {
            &[]
        }
    }

    /// One answer from the host, for the poll that runs every frame.
    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        self.loaded = Some(answer.ask.clone());
        match answer.result {
            Ok(items) => {
                self.items = items;
                Some(Ok(()))
            }
            Err(err) => {
                self.items.clear();
                Some(Err(err))
            }
        }
    }

    /// Runs the callback behind one of the items, on the files the menu was opened for.
    pub fn activate(&self, index: usize) -> Result<(), String> {
        if self.shown.is_none() || self.shown != self.loaded {
            return Ok(());
        }
        let Some(item) = self.items.get(index) else {
            return Ok(());
        };
        let targets = self.loaded.as_ref().map(Ask::targets).unwrap_or(&[]);
        activate_item(item, targets)
    }
}

/// Whether this build has Nautilus to read extensions from.
pub fn supported() -> bool {
    cfg!(target_os = "linux")
}

/// The folders nautilus-python loads Python extensions from, in the order it tries them: the
/// user's data folder first, then each system data folder. Nautilus's own `extensions-4` folder
/// holds the nautilus-python bridge and compiled extensions, not the Python modules.
pub fn dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    dirs_in(home.as_deref(), data_home.as_deref(), &data_dirs)
}

fn dirs_in(home: Option<&Path>, data_home: Option<&Path>, data_dirs: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    match data_home {
        Some(dir) => roots.push(dir.to_path_buf()),
        None => {
            if let Some(home) = home {
                roots.push(home.join(".local/share"));
            }
        }
    }
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            roots.push(path);
        }
    }
    roots
        .into_iter()
        .map(|root| root.join("nautilus-python").join("extensions"))
        .collect()
}

/// The Python extension files Nautilus would load, in folder order with the first copy of a
/// name winning, the way a user extension shadows the system's.
fn python_extensions(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "py") && path.is_file())
            .collect();
        files.sort();
        for file in files {
            let Some(name) = file.file_name() else {
                continue;
            };
            if seen.insert(name.to_owned()) {
                found.push(file);
            }
        }
    }
    found
}

/// How many extensions this machine has for the host to load, for the note the settings panel
/// shows when there are none.
pub fn installed() -> usize {
    python_extensions(&dirs()).len()
}

/// python3 is the interpreter nautilus-python extensions already run under; without it there is
/// nothing to load them with.
#[cfg(not(target_arch = "wasm32"))]
pub fn python() -> Option<PathBuf> {
    if !supported() {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("python3"))
        .find(|candidate| candidate.is_file())
}

#[cfg(target_arch = "wasm32")]
pub fn python() -> Option<PathBuf> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn file_items_in(dirs: &[PathBuf], targets: &[PathBuf]) -> Result<Vec<Item>, String> {
    if python_extensions(dirs).is_empty() {
        return Ok(Vec::new());
    }
    let mut args: Vec<&OsStr> = vec![OsStr::new("list-files")];
    args.extend(targets.iter().map(|path| path.as_os_str()));
    Ok(parse(&run(dirs, &args)?))
}

#[cfg(target_arch = "wasm32")]
fn file_items_in(_dirs: &[PathBuf], _targets: &[PathBuf]) -> Result<Vec<Item>, String> {
    Ok(Vec::new())
}

#[cfg(not(target_arch = "wasm32"))]
fn background_items_in(dirs: &[PathBuf], folder: &Path) -> Result<Vec<Item>, String> {
    if python_extensions(dirs).is_empty() {
        return Ok(Vec::new());
    }
    let folder = folder.to_string_lossy().into_owned();
    let args = [OsStr::new("list-background"), OsStr::new(&folder)];
    Ok(parse(&run(dirs, &args)?))
}

#[cfg(target_arch = "wasm32")]
fn background_items_in(_dirs: &[PathBuf], _folder: &Path) -> Result<Vec<Item>, String> {
    Ok(Vec::new())
}

/// Runs one of an extension's items. The host is started detached: an extension's callback may
/// open a program, talk to a service, or take longer than a frame, and none of that belongs in
/// the window's process.
#[cfg(not(target_arch = "wasm32"))]
pub fn activate_item(item: &Item, targets: &[PathBuf]) -> Result<(), String> {
    let Some(python) = python() else {
        return Err("Nautilus extensions need python3 on the PATH.".into());
    };
    let mut command = Command::new(python);
    command.arg("-c").arg(HOST);
    command.args(host_args(item, targets));
    command.env("SHEATH_NAUTILUS_DIRS", joined(&dirs()));
    rune_tty::spawn_detached(command, &item.label)
}

#[cfg(target_arch = "wasm32")]
pub fn activate_item(_item: &Item, _targets: &[PathBuf]) -> Result<(), String> {
    Err("A browser tab has no Nautilus extensions.".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn host_args<'a>(item: &'a Item, targets: &'a [PathBuf]) -> Vec<&'a OsStr> {
    let mut args: Vec<&OsStr> = vec![
        OsStr::new("activate"),
        item.extension.as_os_str(),
        OsStr::new(&item.name),
    ];
    args.extend(targets.iter().map(|path| path.as_os_str()));
    args
}

#[cfg(not(target_arch = "wasm32"))]
fn joined(dirs: &[PathBuf]) -> std::ffi::OsString {
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Asks the host for a listing and waits a bounded time for its answer.
#[cfg(not(target_arch = "wasm32"))]
fn run(dirs: &[PathBuf], args: &[&OsStr]) -> Result<String, String> {
    let Some(python) = python() else {
        return Err("Nautilus extensions need python3 on the PATH.".into());
    };
    let mut command = Command::new(python);
    command
        .arg("-c")
        .arg(HOST)
        .args(args)
        .env("SHEATH_NAUTILUS_DIRS", joined(dirs))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|err| format!("Couldn’t start python3: {err}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    "A Nautilus extension took too long to answer, so it was stopped.".into(),
                );
            }
            Err(err) => return Err(format!("Couldn’t wait for python3: {err}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("Couldn’t read python3’s answer: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() && stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let line = stderr
            .lines()
            .next()
            .unwrap_or("A Nautilus extension failed.");
        return Err(line.to_owned());
    }
    Ok(stdout)
}

/// One `extension TAB name TAB label TAB sensitive` line per item. The last field is `0` for an
/// item the extension disabled; an older host leaves it out, and those items are enabled.
#[cfg(not(target_arch = "wasm32"))]
fn parse(text: &str) -> Vec<Item> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let extension = fields.next()?.trim();
            let name = fields.next()?.trim();
            let label = fields.next()?.trim();
            if extension.is_empty() || name.is_empty() || label.is_empty() {
                return None;
            }
            let sensitive = fields.next().is_none_or(|field| field.trim() != "0");
            Some(Item {
                extension: PathBuf::from(extension),
                name: name.to_owned(),
                label: label.to_owned(),
                sensitive,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_folders_follow_the_xdg_order_and_only_keep_absolute_system_paths() {
        let dirs = dirs_in(
            Some(Path::new("/home/me")),
            None,
            "/usr/local/share:/usr/share:relative/share",
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/home/me/.local/share/nautilus-python/extensions"),
                PathBuf::from("/usr/local/share/nautilus-python/extensions"),
                PathBuf::from("/usr/share/nautilus-python/extensions"),
            ],
            "the user's folder comes first, and a relative data folder is ignored"
        );

        let dirs = dirs_in(
            Some(Path::new("/home/me")),
            Some(Path::new("/data")),
            "/usr/share",
        );
        assert_eq!(
            dirs.first(),
            Some(&PathBuf::from("/data/nautilus-python/extensions")),
            "XDG_DATA_HOME replaces the home fallback"
        );
    }

    #[test]
    fn a_user_extension_shadows_the_system_one_of_the_same_name() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user/nautilus/extensions-4");
        let system = root.path().join("system/nautilus/extensions-4");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(user.join("nautilus-git.py"), "").unwrap();
        std::fs::write(system.join("nautilus-git.py"), "").unwrap();
        std::fs::write(system.join("nautilus-open.py"), "").unwrap();
        std::fs::write(system.join("nautilus-built.so"), "").unwrap();
        std::fs::write(system.join("notes.txt"), "").unwrap();

        let found = python_extensions(&[user.clone(), system.clone()]);
        assert_eq!(
            found,
            vec![
                user.join("nautilus-git.py"),
                system.join("nautilus-open.py"),
            ],
            "the user's copy beats the system's, and only Python modules are loadable"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn items_default_to_enabled_when_the_host_leaves_the_field_out() {
        let items = parse("/ext/a.py\ta\tA\t1\n/ext/a.py\tb\tB\t0\n/ext/a.py\tc\tC\n");
        assert!(items[0].sensitive);
        assert!(!items[1].sensitive);
        assert!(
            items[2].sensitive,
            "an older host has no field, so the item is enabled"
        );
    }

    #[cfg(target_os = "linux")]
    mod host {
        use super::*;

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
            let items =
                file_items_in(&[dir.path().to_path_buf()], std::slice::from_ref(&target)).unwrap();
            assert_eq!(items.len(), 2, "hidden items are not offered: {items:?}");
            assert_eq!(items[0].name, "States::shown", "the _full method is used");
            assert_eq!(items[0].label, "Shown notes.txt");
            assert!(items[0].sensitive);
            assert_eq!(items[1].name, "States::disabled");
            assert!(!items[1].sensitive, "a disabled item stays disabled");
        }

        #[test]
        fn the_host_lists_a_python_extensions_items_and_skips_a_broken_one() {
            if python().is_none() {
                return;
            }
            let dir = extension();
            let target = dir.path().join("notes.txt");
            std::fs::write(&target, "").unwrap();

            let items =
                file_items_in(&[dir.path().to_path_buf()], std::slice::from_ref(&target)).unwrap();
            assert_eq!(
                items.len(),
                1,
                "one item, and the broken extension is skipped: {items:?}"
            );
            assert_eq!(items[0].label, "Hello notes.txt");
            assert_eq!(items[0].name, "Test::hello");
            assert!(items[0].extension.ends_with("nautilus-test.py"));

            let items = background_items_in(&[dir.path().to_path_buf()], dir.path()).unwrap();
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

            let items =
                file_items_in(&[dir.path().to_path_buf()], std::slice::from_ref(&target)).unwrap();
            let targets = [target];
            let args = host_args(&items[0], &targets);
            run(&[dir.path().to_path_buf()], &args).expect("the host activates the item");
            assert_eq!(
                std::fs::read_to_string(&marker).unwrap(),
                "Test::hello\n",
                "the extension's own callback wrote its marker"
            );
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
            menu.open_files(std::slice::from_ref(&notes));
            assert_eq!(menu.items().len(), 1, "the preloaded items show at once");
            assert_eq!(menu.items()[0].label, "Hello notes.txt");

            // Another selection shows nothing while its own items are being listed.
            menu.open_files(std::slice::from_ref(&other));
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
    }
}
