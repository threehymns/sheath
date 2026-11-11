//! The user's Nautilus (GNOME Files) extensions, offered as menu items.
//!
//! A Nautilus extension is a Python module written against libnautilus-extension, normally
//! loaded by nautilus-python inside GNOME Files. Sheath cannot import one into its own process,
//! so the extensions run in a child Python (`host.py`, embedded below) that stands in for
//! nautilus-python and reports the items they would add to a menu. Only Linux has Nautilus,
//! only Python extensions can be hosted (a compiled `.so` needs a Nautilus process), and the
//! feature stays off until the user turns it on.

#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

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
}

/// The items for the menu that is open, and the files they were asked about. The paths are
/// kept beside the items so choosing one can run it on the same selection without rebuilding
/// the menu's context.
#[derive(Default)]
pub struct Menu {
    items: Vec<Item>,
    targets: Vec<PathBuf>,
}

impl Menu {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.targets.clear();
    }

    /// The items the extension menu providers offer for these files.
    pub fn load_files(&mut self, targets: &[PathBuf]) -> Result<(), String> {
        self.load(targets, |dirs| file_items_in(dirs, targets))
    }

    /// The items the extension menu providers offer for a folder's own background.
    pub fn load_folder(&mut self, folder: &Path) -> Result<(), String> {
        let targets = [folder.to_path_buf()];
        self.load(&targets, |dirs| background_items_in(dirs, folder))
    }

    fn load(
        &mut self,
        targets: &[PathBuf],
        ask: impl FnOnce(&[PathBuf]) -> Result<Vec<Item>, String>,
    ) -> Result<(), String> {
        self.clear();
        if !supported() || targets.is_empty() {
            return Ok(());
        }
        let items = ask(&dirs())?;
        self.items = items;
        self.targets = targets.to_vec();
        Ok(())
    }

    /// Runs the callback behind one of the items, on the files the menu was opened for.
    pub fn activate(&self, index: usize) -> Result<(), String> {
        let Some(item) = self.items.get(index) else {
            return Ok(());
        };
        activate_item(item, &self.targets)
    }
}

/// Whether this build has Nautilus to read extensions from.
pub fn supported() -> bool {
    cfg!(target_os = "linux")
}

/// The folders Nautilus itself loads extensions from, in the order it tries them: the user's
/// data folder first, then each system data folder. The current ABI folder wins over the one
/// older Nautilus releases used.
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
    let mut dirs = Vec::new();
    for abi in ["extensions-4", "extensions-3"] {
        for root in &roots {
            dirs.push(root.join("nautilus").join(abi));
        }
    }
    dirs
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

/// One `extension TAB name TAB label` line per item.
#[cfg(not(target_arch = "wasm32"))]
fn parse(text: &str) -> Vec<Item> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let extension = fields.next()?.trim();
            let name = fields.next()?.trim();
            let label = fields.next()?.trim();
            if extension.is_empty() || name.is_empty() || label.is_empty() {
                return None;
            }
            Some(Item {
                extension: PathBuf::from(extension),
                name: name.to_owned(),
                label: label.to_owned(),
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
                PathBuf::from("/home/me/.local/share/nautilus/extensions-4"),
                PathBuf::from("/usr/local/share/nautilus/extensions-4"),
                PathBuf::from("/usr/share/nautilus/extensions-4"),
                PathBuf::from("/home/me/.local/share/nautilus/extensions-3"),
                PathBuf::from("/usr/local/share/nautilus/extensions-3"),
                PathBuf::from("/usr/share/nautilus/extensions-3"),
            ],
            "the newer ABI folder comes first, and a relative data folder is ignored"
        );

        let dirs = dirs_in(
            Some(Path::new("/home/me")),
            Some(Path::new("/data")),
            "/usr/share",
        );
        assert_eq!(
            dirs.first(),
            Some(&PathBuf::from("/data/nautilus/extensions-4")),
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
    }
}
