#[cfg(not(target_arch = "wasm32"))]
use notify::Watcher;
use rune::Waker;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

/// What a frame's watch poll found.
#[derive(Default)]
pub(super) struct WatchPoll {
    /// A change in the watched folder, so its listing should be read again.
    pub(super) changed: bool,
    /// A watcher that just opened. The folder was listed before it existed, so one more read
    /// covers a change made in between that no event will report.
    pub(super) installed: bool,
}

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
    changes: Option<Receiver<()>>,
    // The worker's answer once its watcher is open: the folder it watches, and its changes.
    #[cfg(not(target_arch = "wasm32"))]
    opened: Option<Receiver<(PathBuf, Receiver<()>)>>,
    // Dropping this tells the worker to drop its watcher and stop.
    #[cfg(not(target_arch = "wasm32"))]
    stopped: Option<Sender<()>>,
    // A watcher a test's `settle` opened. The next poll reports it, so the frame's own path is
    // the one that owes the reconciliation read.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pending_install: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Watch {
    pub(super) fn start(&mut self, path: &Path, wake: Waker) {
        self.wake = Some(wake);
        self.retarget(path);
    }

    /// Points the watch at `path`.
    ///
    /// Opening a folder on a drive that has spun down, or over a network, takes seconds, and the
    /// frame that switches folders must not wait for it. So a worker opens the watcher and the
    /// first frame that sees it lands it, exactly like a folder read that lands in `poll`.
    pub(super) fn retarget(&mut self, path: &Path) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if self.want.as_deref() == Some(path)
            || (self.changes.is_some() && self.path.as_deref() == Some(path))
        {
            return;
        }
        self.stop();
        self.want = Some(path.to_path_buf());
        let watched = path.to_path_buf();
        let seen = watched.clone();
        let (opened_tx, opened) = mpsc::channel();
        let (stopped_tx, stopped) = mpsc::channel();
        // The event callback owns one clone; the worker keeps the other to wake the frame that
        // is waiting to hear the watcher is open.
        let notify_wake = wake.clone();
        let spawned = std::thread::Builder::new()
            .name("sheath-watch".to_owned())
            .spawn(move || {
                let (changes_tx, changes) = mpsc::channel();
                let built =
                    notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                        let Ok(event) = event else {
                            return;
                        };
                        if changed(&event, &seen) && changes_tx.send(()).is_ok() {
                            notify_wake();
                        }
                    });
                let Ok(mut watcher) = built else {
                    return;
                };
                // Opening the folder is the slow part on a resting drive or a share, and the
                // window may have moved on while the watcher was built, so do not read a folder
                // the app has already left.
                if matches!(stopped.try_recv(), Err(TryRecvError::Disconnected)) {
                    return;
                }
                if watcher
                    .watch(&watched, notify::RecursiveMode::NonRecursive)
                    .is_err()
                {
                    return;
                }
                // Hand the changes over, then hold the watcher in this thread until the window
                // asks it to stop: the platform types are not all safe to move between threads.
                // A folder the platform declines leaves the sender to drop, which is how the
                // frame hears that this one cannot be watched.
                if opened_tx.send((watched, changes)).is_err() {
                    return;
                }
                // The watcher is open, but no folder event has asked for a frame: wake one so
                // the read it asked for lands now instead of on the next event or click.
                wake();
                let _ = stopped.recv();
            });
        if spawned.is_err() {
            self.want = None;
            return;
        }
        self.opened = Some(opened);
        self.stopped = Some(stopped_tx);
    }

    fn stop(&mut self) {
        self.changes = None;
        self.path = None;
        self.want = None;
        self.opened = None;
        self.stopped = None;
    }

    /// Lands the watcher a worker opened, or gives up on a folder the platform will not watch.
    /// A watcher for a folder the window has already left is dropped instead.
    ///
    /// A landed watcher asks for one more read: the folder was listed before this watcher
    /// existed, so a change in between was never seen. The caller turns that into `reload`,
    /// which reads on a worker rather than holding up the frame; an archive or a search defers
    /// the request instead of dropping it.
    fn install(&mut self) -> bool {
        let Some(opened) = self.opened.take() else {
            return false;
        };
        match opened.try_recv() {
            Ok((path, changes)) => {
                if self.want.as_deref() != Some(path.as_path()) {
                    // The window left this folder while the watcher was opening: dropping the
                    // stop channel tells the worker to close it.
                    self.stop();
                    return false;
                }
                self.want = None;
                self.path = Some(path);
                self.changes = Some(changes);
                true
            }
            Err(TryRecvError::Empty) => {
                self.opened = Some(opened);
                false
            }
            // The platform would not watch the folder. The next visit asks again rather than
            // giving up on it for the rest of the session.
            Err(TryRecvError::Disconnected) => {
                self.want = None;
                self.stopped = None;
                false
            }
        }
    }

    /// How many watchers this app holds open. Retargeting must keep it at one, whatever the
    /// folder it visits.
    #[cfg(test)]
    pub(super) fn watchers(&self) -> usize {
        usize::from(self.changes.is_some())
    }

    /// Waits for the worker to open the watcher, for the tests that count the app's handles. An
    /// open is left for the next poll, so the frame's own path owes the read it asks for.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        while self.opened.is_some() {
            if self.poll().installed {
                self.pending_install = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub(super) fn poll(&mut self) -> WatchPoll {
        #[cfg(test)]
        let settled = std::mem::take(&mut self.pending_install);
        #[cfg(not(test))]
        let settled = false;
        let mut poll = WatchPoll {
            installed: settled | self.install(),
            ..WatchPoll::default()
        };
        let mut gone = false;
        if let Some(changes) = &self.changes {
            loop {
                match changes.try_recv() {
                    Ok(()) => poll.changed = true,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        gone = true;
                        break;
                    }
                }
            }
        }
        if gone {
            self.stop();
        }
        poll
    }
}

/// A browser tab has no folder to watch; its tree only changes through this app, which reloads
/// the listing itself after every write.
#[cfg(target_arch = "wasm32")]
impl Watch {
    pub(super) fn start(&mut self, _path: &Path, _wake: Waker) {}

    pub(super) fn retarget(&mut self, _path: &Path) {}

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

/// Whether an event means the folder's listing or one of its files changed. Opens, reads and
/// closes are access events: listing the folder and previewing a picture both open files, so
/// treating those as changes would reload the folder once per preview, in a loop.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn changed(event: &notify::Event, dir: &Path) -> bool {
    !matches!(event.kind, notify::EventKind::Access(_))
        && event.paths.iter().any(|path| path.parent() == Some(dir))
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
        // No folder event has happened, so any wake came from the open watcher asking for the
        // frame that lands it and makes that read.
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
}
