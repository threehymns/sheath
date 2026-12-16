//! The user's Nautilus (GNOME Files) extensions, offered as menu items and columns.
//!
//! Nautilus loads extensions as native modules: `.so` files in its `extensions-4` folder that
//! register GObject providers, whichever language compiled them. Python is a bridge rather
//! than a Nautilus feature: nautilus-python is one of those modules, and it embeds CPython to
//! import the scripts in the `nautilus-python/extensions` data folders. Those scripts are the
//! only user-installable extensions, so they are the ones Sheath hosts; loading the native
//! modules would take a GObject host of its own. The scripts run in a child Python (`host.py`,
//! embedded below) that stands in for nautilus-python and reports the items they would add to a
//! menu. Only Linux has Nautilus, and the feature stays off until the user turns it on.
//!
//! Nautilus also runs any executable in the `nautilus/scripts` data folder, in whatever
//! language its shebang names. Those are listed in a Scripts submenu on the same background
//! request and started directly, without Python.
//!
//! Starting the host costs more than a frame, so the items are listed on a background request
//! for the selection the window is on. A menu that opens then reads what has already landed;
//! it never waits on Python. The host itself is long-lived: extensions load once, so their
//! timers and monitors keep running and an `items-updated` signal comes from the same provider
//! instances that answered the listing.

use rune::{Latest, Waker};
use std::collections::{HashMap, VecDeque};
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

mod scripts;

/// The extension host. It is Python because the extensions it loads are Python: it has to
/// import their modules and hand them the Nautilus objects their menu providers expect.
const HOST: &str = include_str!("nautilus/host.py");

/// How long one request may take before the host is killed. A menu provider that hangs would
/// hang GNOME Files too, but a file manager's menu should not wait on a buggy extension.
const TIMEOUT: Duration = Duration::from_secs(3);

/// One item in the Nautilus menu: an extension's, or one of the user's Scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The extension file behind an extension item, the Script's own path, or empty for a
    /// Script subfolder.
    pub extension: PathBuf,
    /// The name the extension gave the item; a Script's name is its file name.
    pub name: String,
    pub label: String,
    /// Whether the extension left the item enabled. A disabled item is shown but cannot run.
    pub sensitive: bool,
    /// The Script this item runs, when it is one; extension items and Script subfolders leave
    /// it empty.
    pub script: Option<PathBuf>,
    /// The item's place in the menu's preorder, which is what `activate` is given.
    pub index: usize,
    /// The items of its submenu, empty for a leaf.
    pub children: Vec<Item>,
}

/// What a menu was asked about: the chosen files, or the folder whose background it is for.
/// It doubles as the request's key, so an answer shows only for the menu that asked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    Files {
        targets: Vec<PathBuf>,
        folder: PathBuf,
    },
    Folder(PathBuf),
}

impl Ask {
    /// What an extension's callback is given: the files, or the folder for a background item,
    /// the way nautilus-python passes them.
    fn targets(&self) -> &[PathBuf] {
        match self {
            Ask::Files { targets, .. } => targets,
            Ask::Folder(folder) => std::slice::from_ref(folder),
        }
    }

    /// The selected files, which Scripts get as arguments. A folder menu has no selection.
    fn selected(&self) -> &[PathBuf] {
        match self {
            Ask::Files { targets, .. } => targets,
            Ask::Folder(_) => &[],
        }
    }

    /// The folder the menu is over: a Script's working directory and current URI.
    fn folder(&self) -> &Path {
        match self {
            Ask::Files { folder, .. } | Ask::Folder(folder) => folder.as_path(),
        }
    }

    /// The extension items this menu would offer and the Scripts beside them. They stay apart
    /// so a later Scripts scan can replace its own half without asking the host again. A host
    /// failure comes back with the Scripts, so one broken extension does not hide them.
    fn run(&self, host: &Host, scripts_dir: Option<&Path>) -> Answer {
        let scripts = scripts_dir.map(scripts::discover).unwrap_or_default();
        let result = match self {
            Ask::Files { targets, .. } => host.files(targets),
            Ask::Folder(folder) => host.background(folder),
        };
        Answer::new(self.clone(), result, scripts)
    }
}

/// Puts the Scripts after extension items already in hand.
fn combine(mut items: Vec<Item>, scripts: Vec<Item>) -> Vec<Item> {
    scripts::append(&mut items, scripts);
    items
}

/// One answer, with what it answered, so a late answer cannot label another menu.
struct Answer {
    ask: Ask,
    /// The extension host's items, without the Scripts submenu.
    base: Vec<Item>,
    /// The Scripts the answer discovered.
    scripts: Vec<Item>,
    /// A host failure to report while still showing the Scripts, which do not need Python.
    error: Option<String>,
}

impl Answer {
    /// Keeps the Scripts when the host fails: they do not need Python.
    fn new(ask: Ask, result: Result<Vec<Item>, String>, scripts: Vec<Item>) -> Answer {
        let (base, error) = match result {
            Ok(items) => (items, None),
            Err(err) => (Vec::new(), Some(err)),
        };
        Answer {
            ask,
            base,
            scripts,
            error,
        }
    }
}

/// A fresh listing of the Scripts folder, running beside the window.
#[cfg(not(target_arch = "wasm32"))]
struct ScriptScan {
    ask: Ask,
    result: Receiver<Vec<Item>>,
}

/// How long a selection has to hold still before the host is started for it. Arrow-keying down
/// a folder changes the selection every few milliseconds, and one host start per pause is
/// enough to have the menu ready.
const PRELOAD_DELAY: Duration = Duration::from_millis(120);

/// The items the open menu shows, and the background request that fills them.
///
/// Listing extension items starts a Python host, so it runs on `Latest` rather than in the
/// frame that opens the menu; the Scripts are listed on the same request. The poll asks for
/// the current menu's items every frame; a run of selection changes debounces to one start,
/// and an answer only shows for the menu that asked for it. Opening the menu reads the cache
/// and never waits on the host.
pub struct Menu {
    host: Arc<Host>,
    items: Vec<Item>,
    /// The folder the user's Scripts live in, when they have one.
    scripts: Option<PathBuf>,
    /// The extension host's items in `items`, without the Scripts submenu.
    base: Vec<Item>,
    /// The Scripts currently in `items`, which a rescan can replace on its own.
    script_items: Vec<Item>,
    /// A Scripts rescan started when the current menu opened.
    #[cfg(not(target_arch = "wasm32"))]
    scan: Option<ScriptScan>,
    /// What `items` are for.
    loaded: Option<Ask>,
    /// The menu on screen, when one is; items show only while this matches `loaded`.
    shown: Option<Ask>,
    jobs: Latest<Answer>,
}

impl Default for Menu {
    fn default() -> Menu {
        Menu::with(Host::shared())
    }
}

impl Menu {
    pub fn with(host: Arc<Host>) -> Menu {
        Menu {
            host,
            items: Vec::new(),
            scripts: scripts::dir(),
            base: Vec::new(),
            script_items: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            scan: None,
            loaded: None,
            shown: None,
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

    /// A menu over a host of its own, for tests with extensions in a temporary folder.
    #[cfg(test)]
    fn at(dirs: Vec<PathBuf>) -> Menu {
        let mut menu = Menu::with(Arc::new(Host::new(dirs)));
        // A test's items must not depend on the Scripts the developer happens to have.
        menu.scripts = None;
        menu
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
            None => Ask::Files {
                targets: targets.to_vec(),
                folder: folder.to_path_buf(),
            },
        };
        self.request(ask);
    }

    /// Shows the items for these files, and the Scripts of the folder they are in, in the row
    /// menu that is opening.
    pub fn open_files(&mut self, targets: &[PathBuf], folder: &Path) {
        let ask = Ask::Files {
            targets: targets.to_vec(),
            folder: folder.to_path_buf(),
        };
        self.shown = Some(ask.clone());
        self.request(ask.clone());
        self.scan_scripts(ask);
    }

    /// Shows the items that act on this folder in the folder menu that is opening.
    pub fn open_folder(&mut self, folder: &Path) {
        let ask = Ask::Folder(folder.to_path_buf());
        self.shown = Some(ask.clone());
        self.request(ask.clone());
        self.scan_scripts(ask);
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
        self.base.clear();
        self.script_items.clear();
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
        self.base.clear();
        self.script_items.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.scan = None;
        }
        self.loaded = None;
        self.shown = None;
    }

    fn request(&self, ask: Ask) {
        if self.loaded.as_ref() == Some(&ask) {
            return;
        }
        let host = self.host.clone();
        let scripts = self.scripts.clone();
        self.jobs
            .request_if_changed(&ask, move |ask| ask.run(&host, scripts.as_deref()));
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

    /// One answer from the host, for the poll that runs every frame. A failed host still leaves
    /// the Scripts it answered with in place, so the menu is not empty because Python broke.
    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        self.loaded = Some(answer.ask.clone());
        self.base = answer.base;
        self.script_items = answer.scripts;
        self.items = combine(self.base.clone(), self.script_items.clone());
        Some(match answer.error {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }

    /// Applies a Scripts rescan. A menu that is open updates in place; a closed one keeps the
    /// fresh list for the next time the same selection is opened. Returns whether the items
    /// the window draws changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn land_scripts(&mut self) -> bool {
        let Some(scan) = self.scan.take() else {
            return false;
        };
        match scan.result.try_recv() {
            Ok(scripts) => {
                // A menu that changed selection while this ran has its own answer on the way;
                // the extension items in hand belong to the selection that asked for them.
                if self.loaded.as_ref() != Some(&scan.ask) {
                    return false;
                }
                self.script_items = scripts;
                self.items = combine(self.base.clone(), self.script_items.clone());
                true
            }
            Err(TryRecvError::Empty) => {
                self.scan = Some(scan);
                false
            }
            Err(TryRecvError::Disconnected) => false,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn land_scripts(&mut self) -> bool {
        false
    }

    /// Lists the Scripts folder again on a worker, so reopening a menu shows what is there
    /// now without waiting for the folder and without asking the extension host again.
    #[cfg(not(target_arch = "wasm32"))]
    fn scan_scripts(&mut self, ask: Ask) {
        let Some(dir) = self.scripts.clone() else {
            return;
        };
        let (send, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(scripts::discover(&dir));
        });
        self.scan = Some(ScriptScan { ask, result });
    }

    #[cfg(target_arch = "wasm32")]
    fn scan_scripts(&mut self, _ask: Ask) {}

    /// Runs one of the items — a Script directly, or an extension's callback — on the files the
    /// menu was opened for. A callback that has already closed its menu still runs the loaded
    /// item; the loaded items and ask identify what the index belongs to. While another menu is
    /// shown and still loading, do nothing.
    pub fn activate(&self, index: usize) -> Result<(), String> {
        if self.shown.is_some() && self.shown != self.loaded {
            return Ok(());
        }
        let Some(item) = find_item(&self.items, index) else {
            return Ok(());
        };
        let Some(ask) = self.loaded.as_ref() else {
            return Ok(());
        };
        activate_item(item, ask)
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
    host: Arc<Host>,
    columns: Vec<Column>,
    loaded: bool,
    jobs: Latest<Result<Vec<Column>, String>>,
}

impl Default for Columns {
    fn default() -> Columns {
        Columns::with(Host::shared())
    }
}

impl Columns {
    pub fn with(host: Arc<Host>) -> Columns {
        Columns {
            host,
            columns: Vec::new(),
            loaded: false,
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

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
        let host = self.host.clone();
        self.jobs.request_if_changed(&(), move |()| host.columns());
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
    host: Arc<Host>,
    values: HashMap<PathBuf, HashMap<String, String>>,
    jobs: Latest<AttributeAnswer>,
}

impl Default for Attributes {
    fn default() -> Attributes {
        Attributes::with(Host::shared())
    }
}

impl Attributes {
    pub fn with(host: Arc<Host>) -> Attributes {
        Attributes {
            host,
            values: HashMap::new(),
            jobs: Latest::default().debounce(PRELOAD_DELAY),
        }
    }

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
        let host = self.host.clone();
        self.jobs
            .request_if_changed(&ask, move |ask| AttributeAnswer {
                result: host.attributes(&ask.attributes, &ask.paths),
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

/// The long-lived extension host. It loads the extensions once and answers every listing over
/// stdin, staying alive between them so a timer or monitor can announce `items-updated` from
/// the same provider instances that produced the items. A request that takes too long kills the
/// host; the next request starts it again.
pub struct Host {
    dirs: Vec<PathBuf>,
    process: Mutex<HostProcess>,
    /// One request at a time, so answers cannot interleave on stdout.
    requests: Mutex<()>,
    lines: Arc<HostLines>,
    wake: Mutex<Option<Waker>>,
}

#[derive(Default)]
struct HostProcess {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

/// What the reader thread has seen: answer lines for the request in flight, and whether an
/// extension announced new items while nothing was being listed.
struct HostLines {
    queue: Mutex<VecDeque<String>>,
    ready: Condvar,
    closed: AtomicBool,
    updated: AtomicBool,
}

impl HostLines {
    fn new() -> HostLines {
        HostLines {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
            updated: AtomicBool::new(false),
        }
    }

    fn restart(&self) {
        self.queue.lock().unwrap().clear();
        self.closed.store(false, Ordering::Relaxed);
        self.updated.store(false, Ordering::Relaxed);
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.ready.notify_all();
    }

    /// Waits for one line of an answer, bounded so a hung extension cannot hold a worker forever.
    fn wait(&self) -> Result<String, String> {
        let deadline = Instant::now() + TIMEOUT;
        let mut queue = self.queue.lock().unwrap();
        loop {
            if let Some(line) = queue.pop_front() {
                return Ok(line);
            }
            if self.closed.load(Ordering::Relaxed) {
                return Err("The Nautilus extension host stopped.".into());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(
                    "A Nautilus extension took too long to answer, so it was stopped.".into(),
                );
            }
            let (next, _) = self
                .ready
                .wait_timeout(queue, deadline - now)
                .expect("the queue lock is not poisoned");
            queue = next;
        }
    }
}

impl Host {
    fn new(dirs: Vec<PathBuf>) -> Host {
        Host {
            dirs,
            process: Mutex::new(HostProcess::default()),
            requests: Mutex::new(()),
            lines: Arc::new(HostLines::new()),
            wake: Mutex::new(None),
        }
    }

    pub fn shared() -> Arc<Host> {
        Arc::new(Host::new(dirs()))
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.wake.lock().unwrap() = Some(waker);
    }

    /// Whether an extension announced new items since the last call.
    pub fn take_update(&self) -> bool {
        self.lines.updated.swap(false, Ordering::Relaxed)
    }

    /// Starts the host when the setting is on. Best effort: the request that needs it reports
    /// the error, and poll also calls this when no menu is open.
    pub fn ensure_started(&self) {
        let _ = self.start();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&self) -> Result<(), String> {
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(());
        }
        let mut process = self.process.lock().unwrap();
        if process
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_none()))
        {
            return Ok(());
        }
        *process = HostProcess::default();
        let Some(python) = python() else {
            return Err("Nautilus extensions need python3 on the PATH.".into());
        };
        let mut command = Command::new(python);
        command
            .arg("-c")
            .arg(HOST)
            .arg("serve")
            .env("SHEATH_NAUTILUS_DIRS", joined(&self.dirs))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|err| format!("Couldn’t start python3: {err}"))?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return Err("Couldn’t read python3’s answer.".into());
        };
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            return Err("Couldn’t talk to python3.".into());
        };
        self.lines.restart();
        let lines = self.lines.clone();
        let wake = self.wake.lock().unwrap().clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim() == "updated" {
                    lines.updated.store(true, Ordering::Relaxed);
                    if let Some(wake) = &wake {
                        wake();
                    }
                } else {
                    lines.queue.lock().unwrap().push_back(line);
                    lines.ready.notify_all();
                }
            }
            lines.close();
        });
        *process = HostProcess {
            child: Some(child),
            stdin: Some(stdin),
        };
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn stop(&self) {
        let mut process = self.process.lock().unwrap();
        if let Some(mut child) = process.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        process.stdin = None;
        drop(process);
        self.lines.close();
    }

    /// Sends one request and waits for the `end` line. The tokens are percent-encoded so a path
    /// with a tab or a newline cannot forge a field.
    fn request(&self, mode: &str, args: &[String]) -> Result<String, String> {
        if !supported() || python_extensions(&self.dirs).is_empty() {
            return Ok(String::new());
        }
        let _serial = self.requests.lock().unwrap();
        self.start()?;
        let mut line = String::from(mode);
        for arg in args {
            line.push('\t');
            line.push_str(&encode(arg));
        }
        line.push('\n');
        {
            let mut process = self.process.lock().unwrap();
            let Some(stdin) = process.stdin.as_mut() else {
                return Err("The Nautilus extension host is not running.".into());
            };
            if stdin
                .write_all(line.as_bytes())
                .and_then(|()| stdin.flush())
                .is_err()
            {
                drop(process);
                self.stop();
                return Err("Couldn’t talk to the Nautilus extension host.".into());
            }
        }
        let mut out = String::new();
        loop {
            match self.lines.wait() {
                Ok(line) if line == "end" => return Ok(out),
                Ok(line) => {
                    out.push_str(&line);
                    out.push('\n');
                }
                Err(err) => {
                    self.stop();
                    return Err(err);
                }
            }
        }
    }

    pub fn files(&self, paths: &[PathBuf]) -> Result<Vec<Item>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        Ok(parse(&self.request("files", &args)?))
    }

    pub fn background(&self, folder: &Path) -> Result<Vec<Item>, String> {
        let folder = folder.to_string_lossy().into_owned();
        Ok(parse(&self.request("background", &[folder])?))
    }

    pub fn columns(&self) -> Result<Vec<Column>, String> {
        Ok(parse_columns(&self.request("columns", &[])?))
    }

    pub fn attributes(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
    ) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
        if attributes.is_empty() || paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec![attributes.len().to_string()];
        args.extend(attributes.iter().cloned());
        args.extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
        Ok(parse_attributes(&self.request("attributes", &args)?))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Percent-encodes a token the host decodes with `urllib.parse.unquote`.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'/' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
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
    if let Some(root) = data_root(home, data_home) {
        roots.push(root);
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

/// The user's data folder: `$XDG_DATA_HOME`, or `~/.local/share` when it is not set.
fn data_root(home: Option<&Path>, data_home: Option<&Path>) -> Option<PathBuf> {
    data_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".local/share")))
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

/// How many Nautilus Scripts this machine has, for the note the settings panel shows when there
/// are none.
pub fn installed_scripts() -> usize {
    scripts::installed()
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

/// Runs one of an extension's items or one of the user's Scripts. Both are started detached:
/// the callback may open a program, talk to a service, or take longer than a frame, and none
/// of that belongs in the window's process.
#[cfg(not(target_arch = "wasm32"))]
fn activate_item(item: &Item, ask: &Ask) -> Result<(), String> {
    if !item.children.is_empty() {
        return Ok(());
    }
    if let Some(script) = &item.script {
        return scripts::run(item, script, ask.selected(), ask.folder());
    }
    let Some(python) = python() else {
        return Err("Nautilus extensions need python3 on the PATH.".into());
    };
    let mut command = Command::new(python);
    command.arg("-c").arg(HOST);
    command.args(host_args(item, ask.targets()));
    command.env("SHEATH_NAUTILUS_DIRS", joined(&dirs()));
    rune_tty::spawn_detached(command, &item.label)
}

#[cfg(target_arch = "wasm32")]
fn activate_item(_item: &Item, _ask: &Ask) -> Result<(), String> {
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

/// Asks a one-shot host for a listing and waits a bounded time for its answer. Only the
/// activation test still uses this path; the window talks to its long-lived host instead.
#[cfg(test)]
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
                script: None,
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
    fn scripts_survive_a_failed_extension_host() {
        let script = Item {
            extension: PathBuf::from("/scripts/run"),
            name: "run".to_owned(),
            label: "run".to_owned(),
            sensitive: true,
            script: Some(PathBuf::from("/scripts/run")),
            index: 0,
            children: Vec::new(),
        };
        let answer = Answer::new(
            Ask::Folder(PathBuf::from("/view")),
            Err("python3 is missing".into()),
            vec![script],
        );
        assert_eq!(answer.error.as_deref(), Some("python3 is missing"));
        assert!(
            answer.base.is_empty(),
            "the host failed, so it has no items"
        );
        let items = combine(answer.base, answer.scripts);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Scripts");
        assert_eq!(items[0].children[0].label, "run");
    }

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

        /// A host over an extension folder, as the window builds one from the standard folders.
        fn host(dirs: &[PathBuf]) -> Host {
            Host::new(dirs.to_vec())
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
import threading
import time
from gi.repository import Nautilus, GObject

state = {"label": "Before"}

class Live(GObject.GObject, Nautilus.MenuProvider):
    def __init__(self):
        threading.Thread(target=self.change, daemon=True).start()

    def get_file_items(self, files):
        return [Nautilus.MenuItem(name="Live::item", label=state["label"])]

    def change(self):
        time.sleep(1.0)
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

            let mut signalled = false;
            for _ in 0..800 {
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

            let items = host(&[dir.path().to_path_buf()])
                .files(std::slice::from_ref(&target))
                .unwrap();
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
    }
}
