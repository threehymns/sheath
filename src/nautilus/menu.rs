use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use rune::{Latest, Waker};

use super::host::{Host, activate_item};
use super::model::{Ask, Item};
use super::paths::supported;
use super::scripts;

/// Puts the Scripts after extension items already in hand.
pub(super) fn combine(mut items: Vec<Item>, scripts: Vec<Item>) -> Vec<Item> {
    scripts::append(&mut items, scripts);
    items
}

/// One answer, with what it answered, so a late answer cannot label another menu.
pub(super) struct Answer {
    ask: Ask,
    /// The extension host's items, without the Scripts submenu.
    pub(super) base: Vec<Item>,
    /// The Scripts the answer discovered.
    pub(super) scripts: Vec<Item>,
    /// A host failure to report while still showing the Scripts, which do not need Python.
    pub(super) error: Option<String>,
}

impl Answer {
    /// Keeps the Scripts when the host fails: they do not need Python.
    pub(super) fn new(ask: Ask, result: Result<Vec<Item>, String>, scripts: Vec<Item>) -> Answer {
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
pub(super) const PRELOAD_DELAY: Duration = Duration::from_millis(120);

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
    pub(super) scripts: Option<PathBuf>,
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
    pub(super) fn at(dirs: Vec<PathBuf>) -> Menu {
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
