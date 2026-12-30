//! A folder's total size, read on demand because walking a tree costs far more than listing
//! the one folder on screen.
//!
//! A walk of a large folder takes seconds, so it runs on `Latest` like a folder scan: a newer
//! request supersedes a queued one, and the frame that lands the answer draws it. A walk that is
//! already running checks the same stop flag at every folder it enters, so moving the selection
//! off a big tree ends the read instead of letting it finish for nobody.

use crate::vfs as fs;
use rune::{Latest, Waker};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A finished walk, with the folder it measured so a stale answer can be dropped.
pub(super) struct Total {
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) items: usize,
    // Whether the walk skipped anything it could not read, so its total is a floor.
    pub(super) incomplete: bool,
}

#[derive(Default)]
pub(super) struct Sizer {
    jobs: Latest<Total>,
    // The folder of the newest request, mirroring the key `jobs` remembers
    // for `request_if_changed`: set when a walk starts and cleared by
    // `cancel` (which forgets the `Latest` key too), so a repeated request
    // can tell a deduped call, which must leave the walk in flight alone,
    // from a starting one.
    asked: Option<PathBuf>,
    // Shared with the walk in flight: set when that walk is no longer wanted.
    stop: Option<Arc<AtomicBool>>,
    // Whether the last landed walk was incomplete. `take` records it here because the
    // caller that lands a walk keeps only the byte and item counts, while the inspector
    // is the one that has to say the total is a floor.
    incomplete: bool,
    // How many walks were called off, so a test can see a filter end one.
    #[cfg(test)]
    called_off: usize,
}

impl Sizer {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn request(&mut self, path: &Path) {
        // The folder already asked for -- walking, landed, or taken --
        // starts no second walk, and must not call off the one in flight:
        // `stop_walk` is only for a request that actually starts. Moving
        // the selection away cancels (`cancel` below, via the caller),
        // which forgets the key, so coming back asks again.
        if self.asked.as_deref() == Some(path) {
            return;
        }
        // Whatever was walking measured a folder nobody is looking at now.
        self.stop_walk();
        self.incomplete = false;
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        self.asked = Some(path.to_path_buf());
        let folder = path.to_path_buf();
        self.jobs.request_if_changed(&folder, move |folder| {
            let (bytes, items, incomplete) = folder_size(&folder, &stop);
            Total {
                path: folder,
                bytes,
                items,
                incomplete,
            }
        });
    }

    pub(super) fn take(&mut self) -> Option<Total> {
        let total = self.jobs.take()?;
        self.incomplete = total.incomplete;
        Some(total)
    }

    pub(super) fn cancel(&mut self) {
        self.stop_walk();
        self.incomplete = false;
        self.asked = None;
        self.jobs.cancel();
    }

    /// Whether the walk that last landed skipped anything unreadable.
    pub(super) fn incomplete(&self) -> bool {
        self.incomplete
    }

    pub(super) fn is_pending(&self) -> bool {
        self.jobs.is_pending()
    }

    fn stop_walk(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Relaxed);
            #[cfg(test)]
            {
                self.called_off += 1;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn called_off(&self) -> usize {
        self.called_off
    }
}

/// Total bytes of the regular files under `path`, how many items that covers, and whether
/// anything was skipped unreadable — an unlistable folder, an entry that failed, or a file
/// whose metadata would not answer — which makes the total a floor, not the whole size.
/// Symlinks are counted as items but never followed, so a link back up the tree cannot loop.
/// Setting `stop` abandons the walk at the next folder it would enter.
pub(super) fn folder_size(path: &Path, stop: &AtomicBool) -> (u64, usize, bool) {
    let mut bytes = 0;
    let mut items = 0;
    let mut incomplete = false;
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            incomplete = true;
            continue;
        };
        for entry in read {
            // A folder with many entries can take a while to list; stop inside the loop too,
            // so moving the selection away ends the walk without reading the rest of it.
            if stop.load(Ordering::Relaxed) {
                return (bytes, items, incomplete);
            }
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            items = items.saturating_add(1);
            let Ok(file_type) = entry.file_type() else {
                incomplete = true;
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() {
                match entry.metadata() {
                    Ok(meta) => bytes = bytes.saturating_add(meta.len()),
                    Err(_) => incomplete = true,
                }
            }
        }
    }
    (bytes, items, incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walking(path: &Path) -> (u64, usize, bool) {
        folder_size(path, &AtomicBool::new(false))
    }

    #[test]
    fn a_folder_adds_up_every_file_below_it() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "one").unwrap();
        fs::create_dir(dir.path().join("inner")).unwrap();
        fs::write(dir.path().join("inner").join("b.txt"), "four").unwrap();
        fs::create_dir(dir.path().join("inner").join("deeper")).unwrap();
        fs::write(dir.path().join("inner").join("deeper").join("c.txt"), "two").unwrap();

        let (bytes, items, incomplete) = walking(dir.path());
        assert_eq!(bytes, 3 + 4 + 3, "every file's bytes are counted");
        assert_eq!(items, 5, "files and folders both count as items");
        assert!(!incomplete, "a tree that read cleanly is whole");
    }

    #[test]
    fn an_empty_folder_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(walking(dir.path()), (0, 0, false));
    }

    #[test]
    fn a_folder_that_cannot_be_listed_makes_the_total_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone");
        assert_eq!(
            walking(&gone),
            (0, 0, true),
            "a folder that answers no listing was skipped, so nothing here is the whole size"
        );
    }

    /// Asking twice for the folder already asked for starts no second walk
    /// and calls off nothing: the stop flag is only spent on a request that
    /// actually starts. `cancel` forgets the folder, so asking again after
    /// it starts a fresh walk that lands.
    #[test]
    fn a_repeated_request_for_one_folder_starts_no_second_walk() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "one").unwrap();
        let mut sizer = Sizer::default();

        sizer.request(dir.path());
        let called = sizer.called_off();
        sizer.request(dir.path());
        assert_eq!(
            sizer.called_off(),
            called,
            "a repeat of the folder being walked calls nothing off"
        );

        let landed = |sizer: &mut Sizer| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                if let Some(total) = sizer.take() {
                    return total;
                }
                assert!(
                    std::time::Instant::now() < until,
                    "the walk did not finish in two seconds"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        let total = landed(&mut sizer);
        assert_eq!(total.path, dir.path());
        assert_eq!(total.bytes, 3);

        sizer.request(dir.path());
        assert!(
            !sizer.is_pending(),
            "the folder already walked is not walked again"
        );
        assert_eq!(
            sizer.called_off(),
            called,
            "and still nothing was called off"
        );

        sizer.cancel();
        sizer.request(dir.path());
        let again = landed(&mut sizer);
        assert_eq!(
            again.bytes, 3,
            "after a cancel the folder is asked for again"
        );
    }

    #[test]
    fn a_walk_that_was_called_off_reads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "one").unwrap();
        let stop = AtomicBool::new(true);
        assert_eq!(
            folder_size(dir.path(), &stop),
            (0, 0, false),
            "a walk that is no longer wanted does not read the tree"
        );
    }
}
