//! Paste and duplicate transfers on a worker, landed on the frame like a folder scan.
//!
//! A paste used to run its whole plan on the press's frame (`copy_entry` per item, a
//! recursive walk per folder), freezing the window for the transfer. The press now only
//! snapshots the request; the worker plans and executes the batch (the synchronous
//! paste's own planning and error wording, moved), and the landing poll spends a landed
//! cut, rewrites the system offer as a copy, and runs `finish_paste`.
//!
//! A transfer is an effect, not a read, so it cannot ride `Latest` bare: a newer request
//! drops an older answer even when it already ran, which for a copy would lose the landing
//! (cut unspent, error unshown) while the files moved. [`Paster`] keeps one request in
//! flight and queues the rest. Navigation does not cancel a transfer, but the landing is
//! origin-guarded: effects and cut-spending stand, while the selection, banner and reload
//! the old folder was owed are not installed over the folder on screen.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use rune::{Latest, Tx, Waker};

use super::files::{self, Clipboard};

/// A finished transfer, with everything the landing spends or guards on.
pub(super) struct Finished {
    generation: u64,
    origin_cwd: PathBuf,
    destination: PathBuf,
    /// The paste's own hold, for the landing that spends a cut. A duplicate holds none.
    clipboard: Option<Clipboard>,
    made: Vec<(PathBuf, String)>,
    error: Option<String>,
}

/// One duplicate candidate, named on the frame that took the press (naming is a stat per
/// chosen row, not per file in the tree) for the worker to copy.
pub(super) struct DuplicateItem {
    pub(super) path: PathBuf,
    pub(super) dir: PathBuf,
    pub(super) new_name: String,
    pub(super) name: String,
}

enum Job {
    Paste {
        generation: u64,
        origin_cwd: PathBuf,
        destination: PathBuf,
        clipboard: Clipboard,
    },
    Duplicate {
        generation: u64,
        origin_cwd: PathBuf,
        items: Vec<DuplicateItem>,
    },
}

impl Job {
    fn generation(&self) -> u64 {
        match self {
            Job::Paste { generation, .. } | Job::Duplicate { generation, .. } => *generation,
        }
    }
}

/// Runs one transfer off the frame and reports what it made or struck.
fn run(job: Job) -> Finished {
    match job {
        Job::Paste {
            generation,
            origin_cwd,
            destination,
            clipboard,
        } => {
            let (made, error) = execute_paste(&clipboard, &destination);
            Finished {
                generation,
                origin_cwd,
                destination,
                clipboard: Some(clipboard),
                made,
                error,
            }
        }
        Job::Duplicate {
            generation,
            origin_cwd,
            items,
        } => {
            let mut made = Vec::new();
            let mut error = None;
            for item in &items {
                match files::copy_entry(&item.path, &item.dir.join(&item.new_name)) {
                    Ok(()) => made.push((item.dir.clone(), item.new_name.clone())),
                    Err(err) => {
                        error = Some(format!("Couldn’t duplicate “{}”: {err}", item.name));
                        break;
                    }
                }
            }
            Finished {
                generation,
                destination: origin_cwd.clone(),
                origin_cwd,
                clipboard: None,
                made,
                error,
            }
        }
    }
}

/// Plans and executes one paste batch: the synchronous paste's own planning and execution,
/// unchanged, run where the frame does not wait for it. The cut-spending clipboard rewrite
/// and `finish_paste` stay on the landing frame (`land_paste`), which needs the frame's
/// `Tx` and `App`.
fn execute_paste(
    clipboard: &Clipboard,
    destination: &Path,
) -> (Vec<(PathBuf, String)>, Option<String>) {
    use crate::vfs as fs;

    let mut made: Vec<(PathBuf, String)> = Vec::new();
    let mut error = None;
    // Sources stepped over without landing: gone, or (for a cut) already here. When
    // every source is one of these the paste landed nothing, which is an error.
    let mut missing: Vec<String> = Vec::new();
    let mut already_here: Vec<String> = Vec::new();
    let label = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    };
    let quoted = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("“{name}”"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // The whole batch is planned before anything moves: every (source, target name) pair
    // is settled — gone and already-here sources stepped over, a folder headed into
    // itself refused, a cut's collisions named — so a batch that cannot land whole
    // lands nothing, rather than stopping halfway with the earlier items already moved.
    // A folder and something inside it held together land once, under the folder.
    let sources = files::without_descendants(
        &clipboard.paths,
        |path| path.as_path(),
        |path| fs::is_dir(path) && !fs::is_symlink(path),
    );
    let mut plan: Vec<(PathBuf, String)> = Vec::new();
    if clipboard.cut {
        let mut claimed: HashSet<String> = HashSet::new();
        let mut existing: Vec<String> = Vec::new();
        let mut duplicates: Vec<String> = Vec::new();
        for path in &sources {
            if !fs::lexists(path) {
                missing.push(label(path));
                continue;
            }
            if path
                .parent()
                .is_some_and(|dir| files::same_folder(dir, destination))
            {
                already_here.push(label(path));
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                missing.push(label(path));
                continue;
            };
            if files::into_itself(path, destination) {
                error = Some("A folder can’t move into itself or one of its folders.".to_owned());
                continue;
            }
            if fs::lexists(&destination.join(&name)) {
                if !existing.contains(&name) {
                    existing.push(name.clone());
                }
            } else if claimed.contains(&files::folded_name(&name)) && !duplicates.contains(&name) {
                duplicates.push(name.clone());
            }
            claimed.insert(files::folded_name(&name));
            plan.push((path.clone(), name));
        }
        if error.is_none() && (!existing.is_empty() || !duplicates.is_empty()) {
            let mut parts = Vec::new();
            if existing.len() == 1 {
                parts.push(format!(
                    "An item named {} already exists in “{}”.",
                    quoted(&existing),
                    destination.display()
                ));
            } else if !existing.is_empty() {
                parts.push(format!(
                    "Items named {} already exist in “{}”.",
                    quoted(&existing),
                    destination.display()
                ));
            }
            if duplicates.len() == 1 {
                parts.push(format!(
                    "Two items named {} can’t both land in “{}”.",
                    quoted(&duplicates),
                    destination.display()
                ));
            } else if !duplicates.is_empty() {
                parts.push(format!(
                    "Items named {} can’t all land in “{}”.",
                    quoted(&duplicates),
                    destination.display()
                ));
            }
            error = Some(parts.join(" "));
        }
    } else {
        let mut claimed: HashSet<String> = HashSet::new();
        let existing = files::exact_listing(destination);
        for path in &sources {
            if !fs::lexists(path) {
                missing.push(label(path));
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                missing.push(label(path));
                continue;
            };
            if files::into_itself(path, destination) {
                error = Some("A folder can’t copy into itself or one of its folders.".to_owned());
                break;
            }
            // Numbered against the names this batch has already claimed, not only the
            // disk: planned arrivals are not there yet to be found. The claims are folded
            // names, so `Notes.txt` and `notes.txt` in one batch number apart instead of
            // the second overwriting the first on a volume that folds case.
            let new_name = files::paste_name_claimed_snapshot(
                destination,
                &name,
                fs::is_dir(path),
                &claimed,
                &existing,
            );
            claimed.insert(files::folded_name(&new_name));
            plan.push((path.clone(), new_name));
        }
    }
    if error.is_none() {
        for (path, name) in &plan {
            let target = destination.join(name);
            let moved = if clipboard.cut {
                files::rename_or_copy(path, &target)
            } else {
                files::copy_entry(path, &target)
            };
            match moved {
                Ok(()) => made.push((destination.to_path_buf(), name.clone())),
                Err(err) => {
                    error = Some(format!(
                        "Couldn’t {} “{}”: {err}",
                        if clipboard.cut { "move" } else { "copy" },
                        label(path)
                    ));
                    break;
                }
            }
        }
    }
    if error.is_none() && made.is_empty() && (!missing.is_empty() || !already_here.is_empty()) {
        let mut parts = Vec::new();
        if !missing.is_empty() {
            parts.push(format!(
                "{} no longer {}.",
                quoted(&missing),
                if missing.len() == 1 {
                    "exists"
                } else {
                    "exist"
                }
            ));
        }
        if !already_here.is_empty() {
            parts.push(format!(
                "{} {} already in this folder.",
                quoted(&already_here),
                if already_here.len() == 1 { "is" } else { "are" }
            ));
        }
        error = Some(parts.join(" "));
    }
    (made, error)
}

/// Transfers in flight and queued behind them, one at a time on a `Latest` (see the
/// module doc): a request made while one is active waits here and starts only from the
/// landing that frees the slot, planning against the disk its turn finds.
#[derive(Default)]
pub(super) struct Paster {
    jobs: Latest<Finished>,
    queued: VecDeque<Job>,
    // Bumped by every request, so each finished transfer carries the number of the
    // request that started it and a landing can tell its own answer from any other.
    generation: u64,
    /// The generation of the request this `Latest` currently holds, until its landing is
    /// taken. `None` is the only state in which a new request may start at once.
    active: Option<u64>,
}

impl Paster {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn request_paste(
        &mut self,
        origin_cwd: PathBuf,
        destination: PathBuf,
        clipboard: Clipboard,
    ) {
        self.generation = self.generation.wrapping_add(1);
        let job = Job::Paste {
            generation: self.generation,
            origin_cwd,
            destination,
            clipboard,
        };
        self.enqueue(job);
    }

    pub(super) fn request_duplicate(&mut self, origin_cwd: PathBuf, items: Vec<DuplicateItem>) {
        self.generation = self.generation.wrapping_add(1);
        let job = Job::Duplicate {
            generation: self.generation,
            origin_cwd,
            items,
        };
        self.enqueue(job);
    }

    fn enqueue(&mut self, job: Job) {
        if self.active.is_some() {
            self.queued.push_back(job);
        } else {
            self.start(job);
        }
    }

    fn start(&mut self, job: Job) {
        self.active = Some(job.generation());
        self.jobs.request(job, run);
    }

    fn start_next(&mut self) {
        if self.active.is_none()
            && let Some(job) = self.queued.pop_front()
        {
            self.start(job);
        }
    }

    /// The landed transfer, once, freeing the slot for the next queued one. A slot whose
    /// worker settled with no answer (it panicked) is freed by `reap_empty` instead, so a
    /// queued transfer behind a dead one still starts.
    fn take(&mut self) -> Option<Finished> {
        let finished = self.jobs.take()?;
        if self.active == Some(finished.generation) {
            self.active = None;
        }
        Some(finished)
    }

    fn reap_empty(&mut self) -> bool {
        if self.active.is_some() && !self.jobs.is_pending() {
            self.active = None;
            self.start_next();
            true
        } else {
            false
        }
    }

    /// Whether a transfer is running on its worker (landed-but-untaken does not count).
    fn worker_running(&self) -> bool {
        self.active.is_some() && self.jobs.is_pending()
    }

    /// Whether anything is running or queued, so a test can wait the transfers out.
    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.active.is_some() || !self.queued.is_empty()
    }
}

impl super::App {
    /// Lands a finished transfer: spends a landed cut, rewriting the system offer as a
    /// copy of the same paths (the move already happened, wherever the window now sits),
    /// then finishes the paste in its origin folder. A window that moved on keeps the
    /// effects and the cut-spending, but takes neither that folder's selection nor its
    /// error banner (the error rides the deferred tag for it); the folder on screen
    /// reloads only when it is where the transfer landed. The next queued transfer
    /// starts either way.
    pub(super) fn land_paste(&mut self, tx: &mut Tx) -> bool {
        let Some(finished) = self.paster.take() else {
            return self.paster.reap_empty();
        };
        let origin_cwd = finished.origin_cwd.clone();
        if let Some(clipboard) = &finished.clipboard
            && clipboard.cut
            && finished.error.is_none()
            && !finished.made.is_empty()
        {
            // A cut is pasted once: the app's own hold of it, when this paste was its,
            // and the system offer with it — rewritten as a copy of the same paths.
            if self
                .clipboard
                .as_ref()
                .is_some_and(|held| held.cut && held.paths == clipboard.paths)
            {
                self.clipboard = None;
            }
            tx.copy_formats(files::clipboard_offer(&clipboard.paths, false));
        }
        if self.cwd == origin_cwd {
            self.finish_paste(finished.made, finished.error, &origin_cwd);
        } else {
            match &finished.error {
                Some(message) => {
                    self.deferred_error = Some((origin_cwd.clone(), message.clone()));
                }
                None => {
                    if self
                        .deferred_error
                        .as_ref()
                        .is_some_and(|(folder, _)| folder == &origin_cwd)
                    {
                        self.deferred_error = None;
                    }
                }
            }
            if self.cwd == finished.destination {
                self.reload();
            }
        }
        self.paster.start_next();
        true
    }

    /// Whether a transfer is in flight or queued, for tests that wait it out.
    #[cfg(test)]
    pub(crate) fn is_paste_pending(&self) -> bool {
        self.paster.is_pending()
    }

    #[cfg(test)]
    pub(crate) fn settle_paste(&mut self) {
        let mut tx = Tx::default();
        self.settle_paste_with(&mut tx);
    }

    /// Waits out every queued transfer, landing each with `tx` as the poll would: a landed
    /// cut's offer rewrite goes to the caller's clipboard, not a throwaway's.
    #[cfg(test)]
    pub(crate) fn settle_paste_with(&mut self, tx: &mut Tx) {
        loop {
            if self.paster.worker_running() {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            if self.land_paste(tx) {
                continue;
            }
            break;
        }
        self.settle_scan();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_duplicate_press_returns_before_the_transfer_lands() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        std::fs::create_dir(&tree).unwrap();
        for i in 0..200 {
            std::fs::write(tree.join(format!("file{i:03}.txt")), "x").unwrap();
        }
        let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
        app.settle_scan();
        app.select_id("f:tree");

        app.duplicate_selection();

        // The copy is in flight (or landed but not yet taken by a poll): the press
        // itself has not finished anything the listing can show.
        assert!(
            app.is_paste_pending(),
            "the duplicate is the worker's, not the press's"
        );
        assert!(
            !app.listing
                .rows()
                .iter()
                .any(|entry| entry.name == "tree copy"),
            "no landed copy in the listing yet"
        );

        app.settle_paste();
        assert_eq!(
            std::fs::read_dir(dir.path().join("tree copy"))
                .unwrap()
                .count(),
            200,
            "the worker copied the tree"
        );
        assert_eq!(
            app.listing.focused(),
            Some("f:tree copy"),
            "the landing selected the copy"
        );
    }

    #[test]
    fn a_transfer_landing_after_navigation_spends_its_effect_but_not_the_old_folders_landing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let alpha = root.join("alpha");
        std::fs::create_dir(&alpha).unwrap();
        std::fs::write(root.join("notes.md"), "notes").unwrap();
        let mut app = super::super::App::open_with(root.clone(), Settings::default());
        app.settle_scan();
        app.select_id("f:notes.md");

        app.duplicate_selection();
        // Leave the folder the duplicate started in before its worker lands.
        app.navigate(alpha.clone());
        app.settle_paste();

        assert_eq!(
            std::fs::read_to_string(root.join("notes copy.md")).unwrap(),
            "notes",
            "the copy landed beside its source anyway"
        );
        assert_eq!(app.cwd, alpha, "still in the folder navigated to");
        assert_eq!(app.error, None, "no banner owed by the folder left behind");
        assert_eq!(
            app.listing.focused(),
            None,
            "the old folder's selection was not installed here"
        );
    }
}
