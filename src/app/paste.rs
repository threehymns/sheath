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

use std::collections::VecDeque;
use std::path::PathBuf;

use rune::{Latest, Waker};

use super::files::{self, Clipboard};

mod execute;
mod land;

/// A finished transfer, with everything the landing spends or guards on.
pub(super) struct Finished {
    generation: u64,
    origin_cwd: PathBuf,
    /// The folders the transfer changed: where made items landed, and for a cut also
    /// each folder an item moved out of. Kept apart from the origin view, so a landing
    /// that finds the window in one of these folders reloads it even when the transfer
    /// started in another (a duplicated search hit lands in the hit's own folder).
    affected: Vec<PathBuf>,
    /// The paste's own hold, for the landing that spends a cut. A duplicate holds none.
    clipboard: Option<Clipboard>,
    made: Vec<(PathBuf, String)>,
    error: Option<String>,
}

/// One duplicate candidate for the worker to copy. Its copy name is chosen when the
/// worker starts it (a Duplicate pressed twice before the first copy lands must number
/// the second arrival, not fail on the first's name), and `identity` is the chosen
/// entry's stamp, rechecked then so a queued duplicate cannot copy a replacement.
pub(super) struct DuplicateItem {
    pub(super) path: PathBuf,
    pub(super) dir: PathBuf,
    pub(super) name: String,
    pub(super) is_dir: bool,
    pub(super) identity: Option<(u64, u64)>,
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
            let (made, affected, error) = execute::execute_paste(&clipboard, &destination);
            Finished {
                generation,
                origin_cwd,
                affected,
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
                // The entry this press chose, or a replacement that took its path
                // while the job queued: only the chosen entry duplicates.
                if item
                    .identity
                    .is_some_and(|id| super::drop::file_identity(&item.path) != Some(id))
                {
                    error = Some(format!(
                        "Couldn’t duplicate “{}”: {}",
                        item.name,
                        files::stale_source()
                    ));
                    break;
                }
                // Naming at the copy's start, against the disk as it stands: an
                // earlier duplicate that has landed since the press holds the first
                // copy name, so this one numbers past it. Exclusive creation stays
                // the last word for a name taken after the check.
                loop {
                    let new_name = files::free_name(&item.dir, &item.name, item.is_dir);
                    match files::copy_entry(&item.path, &item.dir.join(&new_name)) {
                        Ok(()) => {
                            made.push((item.dir.clone(), new_name));
                            break;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(err) => {
                            error = Some(format!("Couldn’t duplicate “{}”: {err}", item.name));
                            break;
                        }
                    }
                }
                if error.is_some() {
                    break;
                }
            }
            let mut affected: Vec<PathBuf> = Vec::new();
            for (dir, _) in &made {
                if !affected.contains(dir) {
                    affected.push(dir.clone());
                }
            }
            Finished {
                generation,
                affected,
                origin_cwd,
                clipboard: None,
                made,
                error,
            }
        }
    }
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
        mut clipboard: Clipboard,
    ) {
        // Stamped here, at acceptance: the worker validates these before planning, so
        // a paste queued behind another transfer cannot act on a replacement a later
        // rename put at a source path (the synchronous paste left no such window).
        clipboard.stamp_sources();
        self.generation = self.generation.wrapping_add(1);
        let job = Job::Paste {
            generation: self.generation,
            origin_cwd,
            destination,
            clipboard,
        };
        self.enqueue(job);
    }

    pub(super) fn request_duplicate(
        &mut self,
        origin_cwd: PathBuf,
        mut items: Vec<DuplicateItem>,
    ) {
        for item in &mut items {
            if item.identity.is_none() {
                item.identity = super::drop::file_identity(&item.path);
            }
        }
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
        // `is_busy`, not `is_pending`: the latter clears the moment a worker lands its
        // answer in the slot, before `take` consumes it, and reaping then would start
        // the next queued job over the unread answer and drop the landing with it.
        // Busy holds until the answer is taken, and clears only for a settled slot
        // with no answer (a panicked worker), which is this reap's whole job.
        if self.active.is_some() && !self.jobs.is_busy() {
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

#[cfg(test)]
mod tests;
