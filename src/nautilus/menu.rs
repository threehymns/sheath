use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rune::{Latest, Waker};

use super::host::Host;
use super::model::{Ask, Item, combine, find_item};
use super::paths::supported;
use super::scripts;
use super::submenus::OpenSubmenus;

/// One answer, with what it answered, so a late answer cannot label another menu.
pub(super) struct Answer {
    ask: Ask,
    /// The extension host's items, without the Scripts submenu.
    pub(super) base: Vec<Item>,
    /// The Scripts the answer discovered.
    pub(super) scripts: Vec<Item>,
    /// When that Scripts snapshot started, to order it against a rescan.
    pub(super) scripts_at: u64,
    /// The host generation the extension items were listed under.
    pub(super) generation: u64,
    /// A host failure to report while still showing the Scripts, which do not need Python.
    pub(super) error: Option<String>,
}

impl Answer {
    /// Keeps the Scripts when the host fails: they do not need Python.
    pub(super) fn new(
        ask: Ask,
        result: Result<Vec<Item>, String>,
        scripts: Vec<Item>,
        scripts_at: u64,
        generation: u64,
    ) -> Answer {
        let (base, error) = match result {
            Ok(items) => (items, None),
            Err(err) => (Vec::new(), Some(err)),
        };
        Answer {
            ask,
            base,
            scripts,
            scripts_at,
            generation,
            error,
        }
    }
}

/// A fresh listing of the Scripts folder, running beside the window.
#[cfg(not(target_arch = "wasm32"))]
struct ScriptScan {
    ask: Ask,
    result: Receiver<(Vec<Item>, u64)>,
}

/// How long a selection has to hold still before the host is started for it. Arrow-keying down
/// a folder changes the selection every few milliseconds, and one host start per pause is
/// enough to have the menu ready.
pub(super) const PRELOAD_DELAY: Duration = Duration::from_millis(120);

/// How long the menu waits before asking again when timed-out hosts still hold work.
const HOST_RETRY: Duration = Duration::from_secs(1);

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
    /// A rescan that finished before its menu's host answer arrived.
    fresh_scripts: Option<(Ask, Vec<Item>, u64)>,
    /// When the Scripts snapshot in `items` started.
    loaded_scripts_at: u64,
    /// A Scripts rescan started when the current menu opened.
    #[cfg(not(target_arch = "wasm32"))]
    scan: Option<ScriptScan>,
    /// Extension activations sent to the host, whose outcomes the poll reports.
    #[cfg(not(target_arch = "wasm32"))]
    activations: Vec<Receiver<Result<(), String>>>,
    /// What `items` are for.
    loaded: Option<Ask>,
    /// The host generation that listed the extension items in `base`.
    loaded_generation: u64,
    /// When a busy host may be asked again, after timed-out hosts finish their work.
    retry_at: Option<Instant>,
    /// The menu on screen, when one is; items show only while this matches `loaded`.
    shown: Option<Ask>,
    /// The submenus open in the menu on screen, by item index.
    open_submenus: OpenSubmenus,
    /// Cleared when listings are suspended or replaced, so queued workers stop before sending.
    listing_cancel: Arc<AtomicBool>,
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
            fresh_scripts: None,
            loaded_scripts_at: 0,
            #[cfg(not(target_arch = "wasm32"))]
            scan: None,
            #[cfg(not(target_arch = "wasm32"))]
            activations: Vec::new(),
            loaded: None,
            loaded_generation: 0,
            retry_at: None,
            shown: None,
            open_submenus: OpenSubmenus::default(),
            listing_cancel: Arc::new(AtomicBool::new(false)),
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

    /// Whether the item's submenu is open in the menu on screen.
    pub fn submenu_open(&self, index: usize) -> bool {
        self.open_submenus.is_open(index)
    }

    /// Records that the item's submenu opened or closed.
    pub fn set_submenu(&mut self, index: usize, open: bool) {
        self.open_submenus.set(index, open);
    }

    /// Keeps the items the window is about to offer ready before a menu asks for them. A menu
    /// that is already open asks for what it is showing, so polling cannot pull it away.
    pub fn preload(&mut self, targets: &[PathBuf], folder: &Path) {
        if !supported() {
            self.stop();
            return;
        }
        self.drop_stale_extensions();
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
        self.open_submenus.clear();
        self.drop_stale_extensions();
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
        self.open_submenus.clear();
        self.drop_stale_extensions();
        let ask = Ask::Folder(folder.to_path_buf());
        self.shown = Some(ask.clone());
        self.request(ask.clone());
        self.scan_scripts(ask);
    }

    /// The open menu is gone; its items stay cached for the next one over the same selection.
    pub fn close(&mut self) {
        self.shown = None;
        self.open_submenus.clear();
    }

    /// An extension said its items changed: forget the cache and ask for the open menu's
    /// items again, so the next frame draws the new ones.
    pub fn refresh(&mut self) {
        self.open_submenus.clear();
        self.cancel_listing();
        self.jobs.cancel();
        self.loaded = None;
        self.loaded_generation = 0;
        self.retry_at = None;
        self.items.clear();
        self.base.clear();
        self.script_items.clear();
        self.loaded_scripts_at = 0;
    }

    /// Whether there is no cached listing, scan, or open menu to clear.
    fn listings_idle(&self) -> bool {
        let idle = self.items.is_empty()
            && self.loaded.is_none()
            && self.shown.is_none()
            && !self.jobs.is_pending()
            && self.fresh_scripts.is_none();
        #[cfg(not(target_arch = "wasm32"))]
        let idle = idle && self.scan.is_none();
        idle
    }

    /// Drops the menu's listings and scans while keeping accepted activation outcomes, so
    /// entering an archive can hide the actions without interrupting work already running.
    pub fn suspend(&mut self) {
        if self.listings_idle() {
            return;
        }
        self.clear_listing();
    }

    /// The setting went off or a picker started: nothing to offer, ask, or keep running.
    pub fn stop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        let idle = self.listings_idle() && self.activations.is_empty();
        #[cfg(target_arch = "wasm32")]
        let idle = self.listings_idle();
        if idle {
            return;
        }
        self.clear_listing();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.activations.clear();
        }
    }

    fn cancel_listing(&mut self) {
        self.listing_cancel.store(true, Ordering::SeqCst);
        self.listing_cancel = Arc::new(AtomicBool::new(false));
    }

    fn clear_listing(&mut self) {
        self.open_submenus.clear();
        self.cancel_listing();
        self.jobs.cancel();
        self.items.clear();
        self.base.clear();
        self.script_items.clear();
        self.fresh_scripts = None;
        self.loaded_scripts_at = 0;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.scan = None;
        }
        self.loaded = None;
        self.loaded_generation = 0;
        self.retry_at = None;
        self.shown = None;
    }

    /// Drops extension items listed by a host generation that is gone, keeping the Scripts.
    fn drop_stale_extensions(&mut self) {
        if self.loaded.is_some() && self.loaded_generation != self.host.generation() {
            self.base.clear();
            self.rebuild_items();
        }
    }

    /// Rebuilds the items from the extension and Scripts lists, closing open submenus so
    /// their indices cannot point at a changed item.
    fn rebuild_items(&mut self) {
        self.open_submenus.clear();
        self.items = combine(self.base.clone(), self.script_items.clone());
    }

    fn request(&mut self, ask: Ask) {
        if self.loaded.as_ref() == Some(&ask) {
            if self.loaded_generation == self.host.generation() {
                if self.retry_at.is_none_or(|at| Instant::now() < at) {
                    // A cached menu still cancels a pending preload for another selection.
                    if self.jobs.is_busy() {
                        self.cancel_listing();
                        self.jobs.cancel();
                    }
                    return;
                }
                // The wait for retained timed-out work is over; ask the host again.
                self.cancel_listing();
                self.jobs.cancel();
            } else {
                // The ask was listed by a host generation that is gone. Clear the retained key
                // so the same ask is listed again by the current host.
                self.cancel_listing();
                self.jobs.cancel();
            }
        }
        self.retry_at = None;
        let generation = self.host.generation();
        let host = self.host.clone();
        let scripts = self.scripts.clone();
        let cancel = self.listing_cancel.clone();
        self.jobs.request_if_changed(&ask, move |ask| {
            ask.run(&host, scripts.as_deref(), generation, &cancel)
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

    /// How long until a busy host may be asked again, when a retry is waiting.
    pub fn retry_in(&self) -> Option<Duration> {
        self.retry_at
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    /// One answer from the host, for the poll that runs every frame. A failed host still leaves
    /// the Scripts it answered with in place, so the menu is not empty because Python broke.
    pub fn land(&mut self) -> Option<Result<(), String>> {
        let answer = self.jobs.take()?;
        Some(self.land_answer(answer))
    }

    fn land_answer(&mut self, answer: Answer) -> Result<(), String> {
        let mut scripts = answer.scripts;
        let mut scripts_at = answer.scripts_at;
        if let Some((ask, fresh, at)) = self.fresh_scripts.take() {
            if ask == answer.ask {
                if at >= scripts_at {
                    scripts = fresh;
                    scripts_at = at;
                }
            } else {
                self.fresh_scripts = Some((ask, fresh, at));
            }
        }
        self.loaded = Some(answer.ask.clone());
        self.loaded_generation = answer.generation;
        self.retry_at = if answer.error.as_deref() == Some(super::host::RETIRED_BUSY) {
            Some(Instant::now() + HOST_RETRY)
        } else {
            None
        };
        self.base = if answer.generation == self.host.generation() {
            answer.base
        } else {
            Vec::new()
        };
        self.script_items = scripts;
        self.loaded_scripts_at = scripts_at;
        self.rebuild_items();
        match answer.error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn show_for_test(&mut self, ask: Ask) {
        self.shown = Some(ask);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn seed_fresh_scripts(&mut self, ask: Ask, scripts: Vec<Item>, at: u64) {
        self.fresh_scripts = Some((ask, scripts, at));
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn accept_answer(&mut self, answer: Answer) -> Result<(), String> {
        self.land_answer(answer)
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn push_activation_for_test(&mut self, result: Receiver<Result<(), String>>) {
        self.activations.push(result);
    }

    /// Applies a Scripts rescan. A menu that is open updates in place; a closed one keeps the
    /// fresh list for the next time the same selection is opened. Returns whether the items
    /// the window draws changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn land_scripts(&mut self) -> bool {
        self.drop_stale_extensions();
        let Some(scan) = self.scan.take() else {
            return false;
        };
        match scan.result.try_recv() {
            Ok((scripts, at)) => {
                if self.loaded.as_ref() == Some(&scan.ask) {
                    if at < self.loaded_scripts_at {
                        return false;
                    }
                    self.script_items = scripts;
                    self.loaded_scripts_at = at;
                    self.rebuild_items();
                    return true;
                }
                // The host answer is still on its way: keep this fresh list so `land`
                // applies it instead of an older Scripts snapshot in that answer.
                if self
                    .fresh_scripts
                    .as_ref()
                    .is_none_or(|(_, _, existing)| *existing < at)
                {
                    self.fresh_scripts = Some((scan.ask, scripts, at));
                }
                false
            }
            Err(TryRecvError::Empty) => {
                self.scan = Some(scan);
                false
            }
            Err(TryRecvError::Disconnected) => false,
        }
    }

    /// Whether a Scripts rescan is still running; only tests need to ask.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn scanning_scripts(&self) -> bool {
        self.scan.is_some()
    }

    /// The outcome of an extension activation started by `activate`, once the host answers.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn land_activation(&mut self) -> Option<Result<(), String>> {
        let mut index = 0;
        while index < self.activations.len() {
            let result = match self.activations[index].try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => {
                    Err("The Nautilus extension host stopped.".into())
                }
                Err(TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
            };
            self.activations.remove(index);
            return Some(result);
        }
        None
    }

    /// Extension activation runs on a worker request; the browser's poll lands its outcome.
    #[cfg(target_arch = "wasm32")]
    pub fn land_activation(&mut self) -> Option<Result<(), String>> {
        None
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
        let host = self.host.clone();
        let (send, result) = mpsc::channel();
        std::thread::spawn(move || {
            let at = scripts::snapshot_stamp();
            let scripts = scripts::discover(&dir);
            let _ = send.send((scripts, at));
            host.wake();
        });
        self.scan = Some(ScriptScan { ask, result });
    }

    #[cfg(target_arch = "wasm32")]
    fn scan_scripts(&mut self, _ask: Ask) {}

    /// Runs one of the items — a Script directly, or an extension's callback through the
    /// running host — on the files the menu was opened for. A callback that has already closed
    /// its menu still runs the loaded item; the loaded items and ask identify what the index
    /// belongs to. While another menu is shown and still loading, do nothing.
    pub fn activate(&mut self, index: usize) -> Result<(), String> {
        if self.shown.is_some() && self.shown != self.loaded {
            return Ok(());
        }
        let Some(item) = find_item(&self.items, index) else {
            return Ok(());
        };
        let Some(ask) = self.loaded.as_ref() else {
            return Ok(());
        };
        if item.script.is_some() {
            return self.host.activate(item, ask);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let host = self.host.clone();
            let item = item.clone();
            let ask = ask.clone();
            let generation = self.loaded_generation;
            let (send, result) = mpsc::channel();
            std::thread::spawn(move || {
                let result = host.activate_at(&item, &ask, generation);
                let _ = send.send(result);
                host.wake();
            });
            self.activations.push(result);
            Ok(())
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err("A browser tab has no Nautilus extensions.".into())
        }
    }
}
