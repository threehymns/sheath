#[cfg(not(target_arch = "wasm32"))]
use notify::Watcher;
use rune::Waker;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

/// What a frame's watch poll found.
#[derive(Default)]
pub(super) struct WatchPoll {
    /// A change in the watched folder, so its listing should be read again.
    pub(super) changed: bool,
    /// A watcher just opened: the folder was listed before it existed, so one more read
    /// covers changes made meanwhile that no event reported.
    pub(super) installed: bool,
    /// The folder was removed/moved, or its watcher ended while still wanted: the frame
    /// must check whether it is still there.
    pub(super) gone: bool,
    /// Why the platform declined to open a watcher for this folder.
    pub(super) error: Option<String>,
}

/// What the watcher's events told the frame, once that it reached it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
enum Change {
    /// The folder's listing or one of its files changed.
    Changed,
    /// The watched folder itself was removed or moved away.
    Gone,
}

/// A worker's answer: the watched folder and its changes, or why opening failed.
#[cfg(not(target_arch = "wasm32"))]
type Opened = Result<(PathBuf, Receiver<Change>, Arc<AtomicBool>, Arc<AtomicBool>), String>;

#[derive(Default)]
pub(super) struct Watch {
    #[cfg(not(target_arch = "wasm32"))]
    wake: Option<Waker>,
    // The folder whose changes reach this app, once a worker has its watcher open.
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<PathBuf>,
    // The folder the app is on, whose watcher a worker is still opening.
    #[cfg(not(target_arch = "wasm32"))]
    want: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    changes: Option<Receiver<Change>>,
    // Flags the callback sets before sending: only false-to-true sends/wakes, so a storm
    // queues one message per poll. `poll` clears before draining; Gone stays separate.
    #[cfg(not(target_arch = "wasm32"))]
    changed_pending: Option<Arc<AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    gone_pending: Option<Arc<AtomicBool>>,
    // Whether the wanted watcher also covers folders below its folder, as a search needs:
    // a match can change deep in the tree while only its top folder is on screen.
    #[cfg(not(target_arch = "wasm32"))]
    recursive: bool,
    // The open watcher's own coverage: recursive once a search asked for it here, until
    // the folder changes. Clearing a search flips only `filter`, never this.
    #[cfg(not(target_arch = "wasm32"))]
    deep: bool,
    #[cfg(not(target_arch = "wasm32"))]
    filter: Option<Arc<AtomicBool>>,
    // The worker's answer once its watcher is open (see `Opened`).
    #[cfg(not(target_arch = "wasm32"))]
    opened: Option<Receiver<Opened>>,
    // Why no worker could be started at all, held for the next poll to report once.
    #[cfg(not(target_arch = "wasm32"))]
    pending_error: Option<String>,
    // Dropping this tells the worker to drop its watcher and stop.
    #[cfg(not(target_arch = "wasm32"))]
    stopped: Option<Sender<()>>,
    // A watcher a test's `settle` opened; the next poll reports it, so the frame's own
    // path owes the reconciliation read.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pending_install: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Watch {
    pub(super) fn start(&mut self, path: &Path, wake: Waker) {
        self.wake = Some(wake);
        self.retarget(path);
    }

    /// Points the watch at `path`. Opening on a spun-down drive takes seconds, so the
    /// switching frame must not wait: a worker opens it and a later frame lands it.
    pub(super) fn retarget(&mut self, path: &Path) {
        self.retarget_with(path, self.recursive);
    }

    /// Points the watch at `path`, recursively when `recursive` says a search is showing there.
    pub(super) fn retarget_with(&mut self, path: &Path, recursive: bool) {
        let Some(wake) = self.wake.clone() else {
            // No watcher yet, but the mode is owed: `start` opens in it later.
            self.recursive = recursive;
            return;
        };
        let same = self.want.as_deref() == Some(path)
            || (self.changes.is_some() && self.path.as_deref() == Some(path));
        if same && (self.deep || !recursive) {
            // Same folder, mode-only ask: a watcher already covering as deep as asked
            // stays (a recursive one covers a plain listing too, its callback filtering
            // deep events out); only a deeper ask respawns it.
            self.recursive = recursive;
            if let Some(filter) = &self.filter {
                filter.store(recursive, Ordering::SeqCst);
            }
            return;
        }
        self.stop();
        self.recursive = recursive;
        self.deep = recursive;
        let filter = Arc::new(AtomicBool::new(recursive));
        self.filter = Some(filter.clone());
        self.want = Some(path.to_path_buf());
        let watched = path.to_path_buf();
        let seen = watched.clone();
        let (opened_tx, opened) = mpsc::channel();
        let (stopped_tx, stopped) = mpsc::channel();
        // The callback owns one wake clone; the worker keeps one to signal the open.
        let notify_wake = wake.clone();
        let spawned = std::thread::Builder::new()
            .name("sheath-watch".to_owned())
            .spawn(move || {
                let (changes_tx, changes) = mpsc::channel();
                let changed_pending = Arc::new(AtomicBool::new(false));
                let gone_pending = Arc::new(AtomicBool::new(false));
                let callback_changed = changed_pending.clone();
                let callback_gone = gone_pending.clone();
                let built =
                    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                        let Ok(event) = event else {
                            return;
                        };
                        let change = if gone_event(&event, &seen) {
                            Some(Change::Gone)
                        } else if changed_in(&event, &seen, filter.load(Ordering::SeqCst)) {
                            Some(Change::Changed)
                        } else {
                            None
                        };
                        if let Some(change) = change {
                            let pending = if matches!(change, Change::Gone) {
                                &callback_gone
                            } else {
                                &callback_changed
                            };
                            if !pending.swap(true, Ordering::SeqCst)
                                && changes_tx.send(change).is_ok()
                            {
                                notify_wake();
                            }
                        }
                    });
                let mut watcher = match built {
                    Ok(watcher) => watcher,
                    Err(error) => {
                        let _ = opened_tx.send(Err(format!(
                            "Couldn’t watch “{}” to notice changes there: {error}",
                            watched.display()
                        )));
                        return;
                    }
                };
                // Opening is slow and the window may have moved on: do not watch a
                // folder already left.
                if matches!(stopped.try_recv(), Err(TryRecvError::Disconnected)) {
                    return;
                }
                let mode = if recursive {
                    notify::RecursiveMode::Recursive
                } else {
                    notify::RecursiveMode::NonRecursive
                };
                if let Err(error) = watcher.watch(&watched, mode) {
                    let _ = opened_tx.send(Err(format!(
                        "Couldn’t watch “{}” to notice changes there: {error}",
                        watched.display()
                    )));
                    return;
                }
                // Hand changes over, then hold the watcher here until told to stop.
                if opened_tx
                    .send(Ok((watched, changes, changed_pending, gone_pending)))
                    .is_err()
                {
                    return;
                }
                // Wake a frame so the requested read lands now, not on the next event/click.
                wake();
                let _ = stopped.recv();
            });
        if let Err(error) = spawned {
            self.pending_error = Some(format!(
                "Couldn’t watch “{}” to notice changes there: {error}",
                path.display()
            ));
            return;
        }
        self.opened = Some(opened);
        self.stopped = Some(stopped_tx);
    }

    fn stop(&mut self) {
        self.changes = None;
        self.changed_pending = None;
        self.gone_pending = None;
        self.filter = None;
        self.deep = false;
        self.path = None;
        self.want = None;
        self.opened = None;
        self.stopped = None;
        self.pending_error = None;
    }

    /// Lands a worker-opened watcher (dropping one for a folder already left) and reports
    /// why opening failed. A landed watcher asks for one more read: the folder was listed
    /// before it existed, so changes meanwhile were never seen; the caller turns that into
    /// `reload`, deferring it for an archive/search. Keeps `want`: the same ask is not
    /// retried, but leaving and returning asks afresh.
    fn install(&mut self) -> (bool, Option<String>) {
        let Some(opened) = self.opened.take() else {
            return (false, None);
        };
        match opened.try_recv() {
            Ok(Ok((path, changes, changed_pending, gone_pending))) => {
                if self.want.as_deref() != Some(path.as_path()) {
                    // Left while opening: dropping the stop channel closes the watcher.
                    self.stop();
                    return (false, None);
                }
                self.want = None;
                self.path = Some(path);
                self.changes = Some(changes);
                self.changed_pending = Some(changed_pending);
                self.gone_pending = Some(gone_pending);
                (true, None)
            }
            Ok(Err(error)) => {
                // Report once via the caller. `want` stays, so the ask is not retried
                // (a filter sync must not respawn a doomed watcher) until re-entered.
                let error = self.want.is_some().then_some(error);
                self.stopped = None;
                (false, error)
            }
            Err(TryRecvError::Empty) => {
                self.opened = Some(opened);
                (false, None)
            }
            // Worker ended without answering (open failures report above): still wanted,
            // that is a failure to report, not to give up on in silence.
            Err(TryRecvError::Disconnected) => {
                let error = self.want.clone().map(|path| {
                    format!(
                        "Couldn’t watch “{}” to notice changes there.",
                        path.display()
                    )
                });
                self.stopped = None;
                (false, error)
            }
        }
    }

    /// Watchers held open; retargeting must keep this at one.
    #[cfg(test)]
    pub(super) fn watchers(&self) -> usize {
        usize::from(self.changes.is_some())
    }

    /// Waits for the worker to open the watcher (for handle-counting tests). The open is
    /// left for the next poll, so the frame's path owes its read.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        while self.opened.is_some() {
            let result = self.poll();
            if result.installed {
                self.pending_install = true;
            }
            // Failures collected here are the frame's to report, not ours to swallow.
            if self.pending_error.is_none() {
                self.pending_error = result.error;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub(super) fn poll(&mut self) -> WatchPoll {
        #[cfg(test)]
        let settled = std::mem::take(&mut self.pending_install);
        #[cfg(not(test))]
        let settled = false;
        let (installed, error) = self.install();
        let mut poll = WatchPoll {
            installed: settled | installed,
            error: error.or_else(|| self.pending_error.take()),
            ..WatchPoll::default()
        };
        if let Some(changes) = &self.changes {
            // Cleared before the drain, not after: an event racing the drain may coalesce
            // with this poll or the next, which is safe because any reload this poll leaves
            // pending rescans after the next clear, seeing changes landed in between.
            if let Some(pending) = &self.changed_pending {
                pending.store(false, Ordering::SeqCst);
            }
            if let Some(pending) = &self.gone_pending {
                pending.store(false, Ordering::SeqCst);
            }
            loop {
                match changes.try_recv() {
                    Ok(Change::Changed) => poll.changed = true,
                    Ok(Change::Gone) => poll.gone = true,
                    Err(TryRecvError::Empty) => break,
                    // Watcher ended while still wanted: report like the folder going
                    // away; the caller checks it is really gone before moving the window.
                    Err(TryRecvError::Disconnected) => {
                        poll.gone = true;
                        break;
                    }
                }
            }
        }
        if poll.gone {
            self.stop();
        }
        poll
    }
}

/// A browser tab has no folder to watch; the app reloads its listing after every write.
#[cfg(target_arch = "wasm32")]
impl Watch {
    pub(super) fn start(&mut self, _path: &Path, _wake: Waker) {}

    pub(super) fn retarget(&mut self, _path: &Path) {}

    pub(super) fn retarget_with(&mut self, _path: &Path, _recursive: bool) {}

    #[cfg(test)]
    pub(super) fn watchers(&self) -> usize {
        0
    }

    #[cfg(test)]
    pub(super) fn settle(&mut self) {}

    pub(super) fn poll(&mut self) -> WatchPoll {
        WatchPoll::default()
    }
}

/// Whether an event means the folder or a file in it changed. Access events (opens,
/// reads, closes) are not changes, or every preview would reload in a loop.
#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn changed(event: &notify::Event, dir: &Path) -> bool {
    changed_in(event, dir, false)
}

/// [`changed`] at any depth when `recursive` (a search below `dir`), direct children
/// only otherwise. The folder's own path is never a change here: [`gone_event`] owns it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn changed_in(event: &notify::Event, dir: &Path, recursive: bool) -> bool {
    !matches!(event.kind, notify::EventKind::Access(_))
        && event.paths.iter().any(|path| {
            if recursive {
                path != dir && path.starts_with(dir)
            } else {
                path.parent() == Some(dir)
            }
        })
}

/// Whether an event removes/moves the watched folder itself, not something in it. Both
/// report on the folder's path, which [`changed`] filters out. A rename onto it also
/// lands here; the caller rechecks before acting.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn gone_event(event: &notify::Event, dir: &Path) -> bool {
    matches!(
        event.kind,
        notify::EventKind::Remove(_)
            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
    ) && event.paths.iter().any(|path| path == dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landed_watcher_asks_for_one_reconciliation() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let mut watch = Watch::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let wake: Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        watch.start(dir.path(), wake);

        let mut installed = 0;
        for _ in 0..400 {
            if watch.poll().installed {
                installed += 1;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(installed, 1, "a watcher that opens asks for one read");
        assert_eq!(watch.watchers(), 1, "the watcher is open");
        // No folder event happened, so any wake came from the open landing its read.
        for _ in 0..100 {
            if wakes.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            wakes.load(Ordering::SeqCst) > 0,
            "the open watcher wakes the window instead of waiting for a click"
        );
        for _ in 0..5 {
            assert!(
                !watch.poll().installed,
                "the reconciliation is asked for once, not every frame"
            );
        }
    }

    #[test]
    fn recursive_changes_reach_below_but_the_folders_own_events_are_still_gone() {
        use notify::event::{AccessKind, AccessMode, DataChange, ModifyKind, RemoveKind};
        use notify::{Event, EventKind};
        use std::path::Path;

        let dir = Path::new("/tmp/photos/album");
        let deep = dir.join("sub").join("deep").join("notes.md");
        let written = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path(deep.clone());
        assert!(
            changed_in(&written, dir, true),
            "in recursive mode a change two folders down reaches the search"
        );
        assert!(
            !changed(&written, dir),
            "in a plain listing only direct children are changes"
        );

        let opened =
            Event::new(EventKind::Access(AccessKind::Open(AccessMode::Any))).add_path(deep.clone());
        assert!(
            !changed_in(&opened, dir, true),
            "opening a deep file to read it is still not a change"
        );

        let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(dir.to_path_buf());
        assert!(
            gone_event(&removed, dir),
            "the folder itself removed is gone"
        );
        assert!(
            !changed_in(&removed, dir, true),
            "and never a recursive change, so it cannot mask the gone"
        );

        let deep_removed = Event::new(EventKind::Remove(RemoveKind::File)).add_path(deep);
        assert!(
            !gone_event(&deep_removed, dir),
            "a deep file removed is not the watched folder gone"
        );
        assert!(
            changed_in(&deep_removed, dir, true),
            "and is a change a showing search must hear about"
        );

        let sibling = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path(Path::new("/tmp/photos/album2/notes.md").to_path_buf());
        assert!(
            !changed_in(&sibling, dir, true),
            "a sibling whose name extends the folder's is not below it"
        );
    }
}
