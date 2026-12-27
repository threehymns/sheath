//! Trash and delete-for-good on a worker, landed on the frame like a folder scan.
//!
//! Submitting either sheet used to run its whole removal loop on the press's frame
//! (`trash::delete` or a recursive removal per item, over a pairwise descendant pass on
//! the batch), so trashing a folder of 20,000 files froze the window for the whole
//! operation. The submit now only snapshots the chosen rows' paths — one pass over the
//! listing, where resolving each id by a linear find would itself be quadratic — and
//! enqueues the batch. The worker runs the old loop unchanged, stop-at-first-failure
//! wording and all, and the landing poll reloads the folder it started in and, on
//! failure, reopens its sheet with the failure the synchronous submit used to report
//! there (or raises it as the folder's deferred error when no sheet was opened).
//!
//! A removal is an effect, not a read, so it cannot ride `Latest` bare: a newer request
//! drops an older answer even when it already ran, which for a removal would lose the
//! landing (reload unasked, failure unshown) while the files went — and a request
//! superseded before it started would never run at all. [`Remover`] therefore keeps one
//! removal in flight and queues the rest, starting each from the landing that frees the
//! slot, the way the paste worker queues its transfers. Navigation does not cancel a
//! removal, but the landing is origin-guarded by generation and by the folder it started
//! in: the effects stand either way, while the reload, the reopened sheet and the error
//! banner owed to the folder left behind are not installed over the folder on screen
//! (the failure stays queued on [`Remover`] for its origin instead of riding the
//! navigation-cleared `deferred_error` slot).

use crate::vfs as fs;
use rune::{Latest, Waker};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use super::Location;
use super::files::without_descendants;
use super::sheets::{Sheet, SheetKind, batch_failure};

/// Which removal a batch runs: to the system Trash, or gone for good. The web build has
/// no system Trash, so its Trash removes for good, exactly as the synchronous loop did.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoveKind {
    Trash,
    Delete,
}

impl From<SheetKind> for RemoveKind {
    fn from(kind: SheetKind) -> RemoveKind {
        match kind {
            SheetKind::Trash => RemoveKind::Trash,
            _ => RemoveKind::Delete,
        }
    }
}

/// One chosen row, snapshotted at submit: everything the worker needs, and nothing it
/// must look up in a listing that may have moved on by the time it runs. `identity`
/// binds the row to the filesystem entry seen at submit, so a replacement swapped into
/// the same path before a queued batch runs is never removed.
#[derive(Clone)]
pub(super) struct RemoveItem {
    path: PathBuf,
    name: String,
    is_dir: bool,
    identity: Option<(u64, u64)>,
}

/// The identity of the entry at `path` itself (a link's own, not its target's), for
/// refusing to remove a replacement that took a queued path's place.
#[cfg(unix)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, OPEN_EXISTING,
    };
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        return None;
    }
    Some((
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(any(unix, windows))]
fn replaced_message(kind: RemoveKind, name: &str) -> String {
    match kind {
        RemoveKind::Trash => {
            format!("Couldn’t move “{name}” to the Trash: it was replaced before removal.")
        }
        RemoveKind::Delete => {
            format!("Couldn’t delete “{name}”: it was replaced before removal.")
        }
    }
}

/// One removal batch, with the folder it started in so its landing can tell whether the
/// window is still there.
struct Job {
    generation: u64,
    origin_cwd: PathBuf,
    kind: RemoveKind,
    items: Vec<RemoveItem>,
}

/// A finished removal: what it ran, where it started, and the failure it stopped at,
/// already worded the way the synchronous loop worded it.
pub(super) struct Removed {
    generation: u64,
    origin_cwd: PathBuf,
    kind: RemoveKind,
    error: Option<String>,
}

/// Runs one batch off the frame: the synchronous loop moved unchanged, descendant
/// suppression and stop-at-first-failure included.
fn run(job: Job) -> Removed {
    // A folder and something inside it chosen together go once, under the folder.
    let items = without_descendants(&job.items, |item| item.path.as_path(), |item| item.is_dir);
    let (verb, rest) = match job.kind {
        RemoveKind::Delete => ("Deleted", ""),
        RemoveKind::Trash if cfg!(target_arch = "wasm32") => ("Deleted", ""),
        RemoveKind::Trash => ("Moved", " to Trash"),
    };
    let total = items.len();
    let mut error = None;
    for (done, item) in items.iter().enumerate() {
        #[cfg(any(unix, windows))]
        let replaced = {
            let current = file_identity(&item.path);
            current.is_some() && current != item.identity
        };
        #[cfg(not(any(unix, windows)))]
        let replaced = false;
        let removed = if replaced {
            #[cfg(any(unix, windows))]
            let err = Err(replaced_message(job.kind, &item.name));
            #[cfg(not(any(unix, windows)))]
            let err = Ok(());
            err
        } else {
            match job.kind {
                RemoveKind::Trash => {
                    // A browser tab has no system Trash, so the web build removes instead.
                    #[cfg(not(target_arch = "wasm32"))]
                    let removed = trash::delete(&item.path).map_err(|err| {
                        format!("Couldn’t move “{}” to the Trash: {err}", item.name)
                    });
                    #[cfg(target_arch = "wasm32")]
                    let removed = fs::remove_all(&item.path)
                        .map_err(|err| format!("Couldn’t delete “{}”: {err}", item.name));
                    removed
                }
                RemoveKind::Delete => {
                    // A link to a folder is removed as a link: following it would delete
                    // the target's contents instead of the row that was chosen.
                    let removed = if fs::is_symlink(&item.path) || !item.is_dir {
                        fs::remove_file(&item.path)
                    } else {
                        fs::remove_dir_all(&item.path)
                    };
                    removed.map_err(|err| format!("Couldn’t delete “{}”: {err}", item.name))
                }
            }
        };
        if let Err(failure) = removed {
            error = Some(batch_failure(done, total, verb, rest, failure));
            break;
        }
    }
    Removed {
        generation: job.generation,
        origin_cwd: job.origin_cwd,
        kind: job.kind,
        error,
    }
}

/// One removal failure waiting to be presented when the window is in its origin folder
/// with no scan in flight and no other error already occupying the banner. Kept outside
/// `App.deferred_error` so navigation cannot discard it before the user returns.
struct PendingFailure {
    origin_cwd: PathBuf,
    message: String,
}

/// Removals in flight and queued behind them, one at a time on a `Latest` (see the
/// module doc): a submit made while one is active waits here and starts only from the
/// landing that frees the slot. The sheet a batch was submitted from stays on this side
/// of the worker — queued beside its job, in flight beside the running one — so the
/// worker closure carries only paths, and a failure can reopen the very sheet it came
/// from. Unreported failures wait in `pending_failures` until presented in their origin
/// folder, so neither navigation nor another batch discards them.
#[derive(Default)]
pub(super) struct Remover {
    jobs: Latest<Removed>,
    queued: VecDeque<(Job, Option<Sheet>)>,
    active_sheet: Option<Sheet>,
    pending_failures: VecDeque<PendingFailure>,
    // Bumped by every request, so each finished removal carries the number of the
    // request that started it and a landing can tell its own answer from any other.
    generation: u64,
    /// The generation of the request this `Latest` currently holds, until its landing is
    /// taken. `None` is the only state in which a new request may start at once.
    active: Option<u64>,
}

impl Remover {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn request(
        &mut self,
        origin_cwd: PathBuf,
        kind: RemoveKind,
        items: Vec<RemoveItem>,
        sheet: Option<Sheet>,
    ) {
        self.generation = self.generation.wrapping_add(1);
        let job = Job {
            generation: self.generation,
            origin_cwd,
            kind,
            items,
        };
        if self.active.is_some() {
            self.queued.push_back((job, sheet));
        } else {
            self.start(job, sheet);
        }
    }

    fn start(&mut self, job: Job, sheet: Option<Sheet>) {
        self.active = Some(job.generation);
        self.active_sheet = sheet;
        self.jobs.request(job, run);
    }

    fn start_next(&mut self) {
        if self.active.is_none()
            && let Some((job, sheet)) = self.queued.pop_front()
        {
            self.start(job, sheet);
        }
    }

    /// The landed removal and the sheet it was submitted from, once, freeing the slot
    /// for the next queued one. An answer whose generation is not the active one is not
    /// expected — `Latest` hands over only the newest request, which is the active one
    /// — but it is handed back without the active sheet, which belongs to the removal
    /// still running.
    fn take(&mut self) -> Option<(Removed, Option<Sheet>)> {
        let finished = self.jobs.take()?;
        if self.active == Some(finished.generation) {
            self.active = None;
            Some((finished, self.active_sheet.take()))
        } else {
            Some((finished, None))
        }
    }

    /// Frees a slot whose worker settled with no answer (it panicked), so a queued
    /// removal behind a dead one still starts. Uses `is_busy()` so a result that landed
    /// between `take()` and this check stays protected until the next poll takes it.
    fn reap_empty(&mut self) -> bool {
        if self.active.is_some() && !self.jobs.is_busy() {
            self.active = None;
            self.active_sheet = None;
            self.start_next();
            true
        } else {
            false
        }
    }

    fn push_failure(&mut self, origin_cwd: PathBuf, message: String) {
        self.pending_failures.push_back(PendingFailure {
            origin_cwd,
            message,
        });
    }

    fn has_pending_failure_for(&self, origin_cwd: &Path) -> bool {
        self.pending_failures
            .iter()
            .any(|failure| failure.origin_cwd == origin_cwd)
    }

    fn take_failure_for(&mut self, origin_cwd: &Path) -> Option<String> {
        let index = self
            .pending_failures
            .iter()
            .position(|failure| failure.origin_cwd == origin_cwd)?;
        self.pending_failures
            .remove(index)
            .map(|failure| failure.message)
    }

    /// Whether a removal is running on its worker (landed-but-untaken does not count).
    #[cfg(test)]
    fn worker_running(&self) -> bool {
        self.active.is_some() && self.jobs.is_pending()
    }

    /// Whether anything is running or queued, so a test can wait the removals out.
    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.active.is_some() || !self.queued.is_empty()
    }
}

/// The words for a batch whose rows no longer resolve: the synchronous handlers' own.
fn missing_message(targets: &[String]) -> String {
    if targets.len() > 1 {
        "Those items are no longer in this folder.".into()
    } else {
        "That item is no longer in this folder.".into()
    }
}

impl super::App {
    /// Snapshots the rows `targets` name, in the order the sheet lists them: one pass
    /// over the listing into a set lookup per row, where resolving each id by the
    /// listing's linear find would make a 20,000-row submit quadratic before any file
    /// is touched. Rows the listing no longer has are skipped, as the synchronous
    /// handlers skipped them.
    fn removal_snapshot(&self, targets: &[String]) -> Vec<RemoveItem> {
        let wanted: HashSet<&str> = targets.iter().map(String::as_str).collect();
        let mut found: HashMap<&str, RemoveItem> = HashMap::new();
        for entry in self.listing.rows() {
            if wanted.contains(entry.id.as_str()) {
                found
                    .entry(entry.id.as_str())
                    .or_insert_with(|| RemoveItem {
                        path: entry.path.clone(),
                        name: entry.name.clone(),
                        is_dir: entry.is_dir,
                        identity: file_identity(&entry.path),
                    });
            }
        }
        targets
            .iter()
            .filter_map(|id| found.get(id.as_str()))
            .cloned()
            .collect()
    }

    /// Enqueues a removal the confirmations were skipped for, from the rows chosen
    /// right now. A batch that resolves to nothing reports it at once, as the press
    /// used to; a batch that resolves goes to the worker and its landing.
    pub(super) fn remove_direct(&mut self, kind: SheetKind, targets: &[String]) {
        let items = self.removal_snapshot(targets);
        if items.is_empty() {
            self.error = Some(missing_message(targets));
            return;
        }
        self.remover
            .request(self.cwd.clone(), kind.into(), items, None);
    }

    /// Enqueues a submitted sheet's removal, keeping the sheet itself for the landing
    /// that may reopen it. Only the nothing-left-to-remove case answers here — with the
    /// sheet handed back for `submit_sheet` to reopen over it, as it always did.
    pub(super) fn remove_from_sheet(&mut self, sheet: Sheet) -> Result<(), Box<(Sheet, String)>> {
        let items = self.removal_snapshot(&sheet.targets);
        if items.is_empty() {
            let message = missing_message(&sheet.targets);
            return Err(Box::new((sheet, message)));
        }
        let kind = sheet.kind.into();
        self.remover
            .request(self.cwd.clone(), kind, items, Some(sheet));
        Ok(())
    }

    /// Lands a finished removal and presents any pending removal failure owed to the
    /// folder on screen. Still in the folder it started in (and not inside an archive
    /// open there): the folder reloads, the error clears on success unless an earlier
    /// unreported failure for that folder is still waiting, and on failure the sheet it
    /// came from reopens over its failure — unless another sheet has opened since, which
    /// is never clobbered: that failure, and a direct (sheetless) failure, show on the
    /// folder's banner and stay queued in `Remover` until the reload scan finishes so
    /// the scan cannot wipe them. A window that moved on (or opened an archive) keeps the
    /// removals themselves and queues the failure separately from `deferred_error` so
    /// returning to the origin folder still presents it. The next queued removal starts
    /// either way.
    pub(super) fn land_remove(&mut self) -> bool {
        let mut changed = false;
        if let Some((finished, sheet)) = self.remover.take() {
            let origin_cwd = finished.origin_cwd;
            let still_here = self.location() == Location::Folder(origin_cwd.clone());
            match finished.error {
                None => {
                    if still_here {
                        self.reload();
                        if !self.remover.has_pending_failure_for(&origin_cwd) {
                            self.clear_error();
                        }
                    }
                }
                Some(message) => {
                    if still_here {
                        self.reload();
                        match sheet {
                            Some(mut sheet) if self.sheet.is_none() => {
                                let refocus = finished.kind != RemoveKind::Trash;
                                sheet.error = Some(message);
                                sheet.edit.focused = refocus;
                                self.sheet = Some(sheet);
                            }
                            _ => {
                                if self.error.is_none() {
                                    self.error = Some(message.clone());
                                }
                                self.remover.push_failure(origin_cwd, message);
                            }
                        }
                    } else {
                        self.remover.push_failure(origin_cwd, message);
                    }
                }
            }
            self.remover.start_next();
            changed = true;
        } else {
            changed |= self.remover.reap_empty();
        }
        changed |= self.present_pending_remove_failure();
        changed
    }

    fn present_pending_remove_failure(&mut self) -> bool {
        if self.is_scanning() || self.error.is_some() {
            return false;
        }
        let Location::Folder(cwd) = self.location() else {
            return false;
        };
        let Some(message) = self.remover.take_failure_for(&cwd) else {
            return false;
        };
        self.error = Some(message);
        true
    }

    /// Whether a removal is in flight or queued, for tests that wait it out.
    #[cfg(test)]
    pub(crate) fn is_remove_pending(&self) -> bool {
        self.remover.is_pending()
    }

    /// Waits out every queued removal, landing each as the poll would. Tests only: a
    /// window lands removals in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_remove(&mut self) {
        loop {
            if self.remover.worker_running() {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            if self.land_remove() {
                continue;
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests;
