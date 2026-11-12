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
use std::collections::HashMap;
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
    /// The item's place in the host's preorder, which is what `activate` is given.
    pub index: usize,
    /// The items of its submenu, empty for a leaf.
    pub children: Vec<Item>,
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

    /// An extension said its items changed: forget the cache and ask for the open menu's
    /// items again, so the next frame draws the new ones.
    pub fn refresh(&mut self) {
        self.jobs.cancel();
        self.loaded = None;
        self.items.clear();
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

    /// The items the open menu offers, each with its submenu. Empty while the host is still
    /// answering, so a menu never shows another selection's items.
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
        let Some(item) = find_item(&self.items, index) else {
            return Ok(());
        };
        let targets = self.loaded.as_ref().map(Ask::targets).unwrap_or(&[]);
        activate_item(item, targets)
    }
}

/// The item at one of the host's preorder positions, submenus included.
fn find_item(items: &[Item], index: usize) -> Option<&Item> {
    for item in items {
        if item.index == index {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, index) {
            return Some(found);
        }
    }
    None
}

/// A list column an extension adds, fed by an attribute its InfoProvider sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub label: String,
    pub attribute: String,
}

/// The columns the extensions offer, loaded once with the rest of a session.
pub struct Columns {
    columns: Vec<Column>,
    loaded: bool,
    jobs: Latest<Result<Vec<Column>, String>>,
}

impl Default for Columns {
    fn default() -> Columns {
        Columns {
            columns: Vec::new(),
            loaded: false,
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }
}

impl Columns {
    pub fn set_waker(&self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Asks the host once for every column the installed extensions add.
    pub fn preload(&mut self) {
        if !supported() || self.loaded {
            return;
        }
        let dirs = dirs();
        self.jobs
            .request_if_changed(&(), move |()| columns_in(&dirs));
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let result = self.jobs.take()?;
        self.loaded = true;
        match result {
            Ok(columns) => {
                self.columns = columns;
                Some(Ok(()))
            }
            Err(err) => {
                self.columns.clear();
                Some(Err(err))
            }
        }
    }

    pub fn stop(&mut self) {
        if !self.loaded && self.columns.is_empty() && !self.jobs.is_pending() {
            return;
        }
        self.jobs.cancel();
        self.columns.clear();
        self.loaded = false;
    }
}

/// What `Attributes` was asked for: the columns' attributes and the rows that need them.
#[derive(Clone, PartialEq, Eq)]
struct AttributeAsk {
    attributes: Vec<String>,
    paths: Vec<PathBuf>,
}

struct AttributeAnswer {
    result: Result<HashMap<PathBuf, HashMap<String, String>>, String>,
}

/// The attribute values the extension columns need, for the rows in the view.
///
/// InfoProviders fill these per file, so the list asks for a whole view at once rather than a
/// process per row. Without extension columns nothing is asked for.
pub struct Attributes {
    values: HashMap<PathBuf, HashMap<String, String>>,
    jobs: Latest<AttributeAnswer>,
}

impl Default for Attributes {
    fn default() -> Attributes {
        Attributes {
            values: HashMap::new(),
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }
}

impl Attributes {
    pub fn set_waker(&self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    /// One attribute of one row, or nothing when the extension did not set it.
    pub fn get(&self, path: &Path, attribute: &str) -> &str {
        self.values
            .get(path)
            .and_then(|attributes| attributes.get(attribute))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn preload(&mut self, attributes: &[String], paths: &[PathBuf]) {
        if !supported() || attributes.is_empty() || paths.is_empty() {
            self.stop();
            return;
        }
        let ask = AttributeAsk {
            attributes: attributes.to_vec(),
            paths: paths.to_vec(),
        };
        let dirs = dirs();
        self.jobs
            .request_if_changed(&ask, move |ask| AttributeAnswer {
                result: attributes_in(&dirs, &ask.attributes, &ask.paths),
            });
    }

    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        match answer.result {
            Ok(values) => {
                self.values = values;
                Some(Ok(()))
            }
            Err(err) => {
                self.values.clear();
                Some(Err(err))
            }
        }
    }

    pub fn stop(&mut self) {
        if self.values.is_empty() && !self.jobs.is_pending() {
            return;
        }
        self.jobs.cancel();
        self.values.clear();
    }
}

/// How wide one extension column is drawn; they are static, so a folder's rows line up without
/// a per-folder width that the user would have to resize again elsewhere.
pub const COLUMN_WIDTH: f32 = 140.0;

/// The long-lived half of the extension host: it loads the extensions once and keeps their main
/// loop running, so a timer or monitor can announce `items-updated` between listings. Listing
/// itself stays one-shot, so an answer never waits on a signal that may never come.
pub struct Watch {
    child: Option<std::process::Child>,
    updated: std::sync::Arc<std::sync::atomic::AtomicBool>,
    wake: Option<Waker>,
}

impl Default for Watch {
    fn default() -> Watch {
        Watch {
            child: None,
            updated: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            wake: None,
        }
    }
}

impl Watch {
    pub fn set_waker(&mut self, waker: Waker) {
        self.wake = Some(waker);
    }

    /// Whether an extension announced new items since the last call.
    pub fn take_update(&self) -> bool {
        self.updated
            .swap(false, std::sync::atomic::Ordering::Relaxed)
    }

    /// Starts the watcher when the setting is on, or restarts it after it exited.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(&mut self) {
        if self
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()))
        {
            return;
        }
        self.child = None;
        let dirs = dirs();
        if !supported() || python_extensions(&dirs).is_empty() {
            return;
        }
        let Some(python) = python() else {
            return;
        };
        let mut command = Command::new(python);
        command
            .arg("-c")
            .arg(HOST)
            .arg("watch")
            .env("SHEATH_NAUTILUS_DIRS", joined(&dirs))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = command.spawn() else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };
        let updated = self.updated.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim() == "updated" {
                    updated.store(true, std::sync::atomic::Ordering::Relaxed);
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
            }
        });
        self.child = Some(child);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn start(&mut self) {}

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.updated
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop();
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

#[cfg(not(target_arch = "wasm32"))]
fn columns_in(dirs: &[PathBuf]) -> Result<Vec<Column>, String> {
    if python_extensions(dirs).is_empty() {
        return Ok(Vec::new());
    }
    Ok(parse_columns(&run(dirs, &[OsStr::new("list-columns")])?))
}

#[cfg(target_arch = "wasm32")]
fn columns_in(_dirs: &[PathBuf]) -> Result<Vec<Column>, String> {
    Ok(Vec::new())
}

#[cfg(not(target_arch = "wasm32"))]
fn attributes_in(
    dirs: &[PathBuf],
    attributes: &[String],
    paths: &[PathBuf],
) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
    if python_extensions(dirs).is_empty() || attributes.is_empty() || paths.is_empty() {
        return Ok(HashMap::new());
    }
    let mut args: Vec<&OsStr> = vec![OsStr::new("attributes")];
    args.extend(attributes.iter().map(|attribute| OsStr::new(attribute)));
    args.push(OsStr::new("--"));
    args.extend(paths.iter().map(|path| path.as_os_str()));
    Ok(parse_attributes(&run(dirs, &args)?))
}

#[cfg(target_arch = "wasm32")]
fn attributes_in(
    _dirs: &[PathBuf],
    _attributes: &[String],
    _paths: &[PathBuf],
) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
    Ok(HashMap::new())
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

/// One line per item, in preorder: `extension TAB depth TAB name TAB label TAB sensitive`.
/// The last field is `0` for an item the extension disabled; an older host leaves it out, and
/// those items are enabled. Deeper lines belong to the item before them.
#[cfg(not(target_arch = "wasm32"))]
fn parse(text: &str) -> Vec<Item> {
    let mut flat = Vec::new();
    let mut index = 0;
    for line in text.lines() {
        let mut fields = line.splitn(5, '\t');
        let (Some(extension), Some(depth), Some(name), Some(label)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(depth) = depth.trim().parse::<usize>() else {
            continue;
        };
        let (extension, name, label) = (extension.trim(), name.trim(), label.trim());
        if extension.is_empty() || name.is_empty() || label.is_empty() {
            continue;
        }
        let sensitive = fields.next().is_none_or(|field| field.trim() != "0");
        flat.push((
            depth,
            Item {
                extension: PathBuf::from(extension),
                name: name.to_owned(),
                label: label.to_owned(),
                sensitive,
                index,
                children: Vec::new(),
            },
        ));
        index += 1;
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(usize, Item)> = Vec::new();
    for (depth, mut item) in flat.into_iter().rev() {
        while stack.last().is_some_and(|(deeper, _)| *deeper > depth) {
            let (_, child) = stack.pop().expect("the stack is not empty");
            item.children.push(child);
        }
        if depth == 0 {
            roots.push(item);
        } else {
            stack.push((depth, item));
        }
    }
    roots.reverse();
    roots
}

/// `extension TAB name TAB label TAB attribute`, one per extension column.
#[cfg(not(target_arch = "wasm32"))]
fn parse_columns(text: &str) -> Vec<Column> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let _extension = fields.next()?;
            let name = fields.next()?.trim();
            let label = fields.next()?.trim();
            let attribute = fields.next()?.trim();
            if attribute.is_empty() {
                return None;
            }
            Some(Column {
                name: name.to_owned(),
                label: if label.is_empty() {
                    name.to_owned()
                } else {
                    label.to_owned()
                },
                attribute: attribute.to_owned(),
            })
        })
        .collect()
}

/// `path TAB attribute TAB value`, one per value an InfoProvider set.
#[cfg(not(target_arch = "wasm32"))]
fn parse_attributes(text: &str) -> HashMap<PathBuf, HashMap<String, String>> {
    let mut values: HashMap<PathBuf, HashMap<String, String>> = HashMap::new();
    for line in text.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(path), Some(attribute), Some(value)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (path, attribute, value) = (path.trim(), attribute.trim(), value.trim());
        if path.is_empty() || attribute.is_empty() {
            continue;
        }
        values
            .entry(PathBuf::from(path))
            .or_default()
            .insert(attribute.to_owned(), value.to_owned());
    }
    values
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
        let items = parse("/ext/a.py\t0\ta\tA\t1\n/ext/a.py\t0\tb\tB\t0\n/ext/a.py\t0\tc\tC\n");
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

        fn watcher() -> tempfile::TempDir {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(
                dir.path().join("nautilus-watch.py"),
                r#"
from gi.repository import Nautilus, GObject

class Watch(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        self.emit_items_updated_signal()
"#,
            )
            .unwrap();
            dir
        }

        #[test]
        fn the_watch_host_reports_an_items_updated_signal() {
            if python().is_none() {
                return;
            }
            let dir = watcher();
            let mut command = Command::new(python().unwrap());
            command
                .arg("-c")
                .arg(HOST)
                .arg("watch")
                .env("SHEATH_NAUTILUS_DIRS", joined(&[dir.path().to_path_buf()]))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = command.spawn().expect("the watcher starts");
            let stdout = child.stdout.take().expect("the watcher has stdout");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut line = String::new();
                let _ = std::io::BufReader::new(stdout).read_line(&mut line);
                let _ = tx.send(line);
            });
            let line = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("the watcher announces the change");
            assert_eq!(line.trim(), "updated");
            let _ = child.kill();
            let _ = child.wait();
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

            let items = file_items_in(&dirs, std::slice::from_ref(&target)).unwrap();
            assert_eq!(
                items[0].label, "State: ready",
                "the menu item sees the attribute its InfoProvider set"
            );

            let columns = columns_in(&dirs).unwrap();
            assert_eq!(columns.len(), 1);
            assert_eq!(columns[0].label, "State");
            assert_eq!(columns[0].attribute, "state");

            let values =
                attributes_in(&dirs, &["state".to_owned()], std::slice::from_ref(&target)).unwrap();
            assert_eq!(
                values
                    .get(&target)
                    .and_then(|attributes| attributes.get("state"))
                    .map(String::as_str),
                Some("ready")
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
            let items =
                file_items_in(&[dir.path().to_path_buf()], std::slice::from_ref(&target)).unwrap();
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
