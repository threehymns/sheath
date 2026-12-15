//! Archive extraction and cached opens on a worker, landed on the frame like a
//! folder scan.
//!
//! Extracting used to run its whole plan on the sheet submit's frame — every
//! entry decompressed and written before the window could paint again, which
//! for a large archive is seconds to minutes of a frozen window. The submit
//! now only validates the destination and snapshots an owned plan (where each
//! entry lands is settled there, numbering included); the worker streams the
//! entries out of a reconstructed archive, and the landing poll reloads and
//! reports, guarded by the location the batch started in: a window that moved
//! on keeps the extraction's effects but takes neither its reload nor its
//! sheet, deferring an error to the location left behind instead. The guard
//! is the full location, not its folder: two archives in one folder share a
//! cwd, so only the archive (and its inner folder) tells them apart.
//!
//! A transfer is an effect, not a read, so it cannot ride `Latest` bare: a
//! newer request would drop an older answer even when it already ran, losing
//! the landing while the files landed. [`Extractor`] therefore keeps one
//! batch in flight (tagged with its generation) and queues the rest behind
//! it, each landing exactly once. Opening an archived entry rides the same
//! queue: its bytes stream to the cache folder on the worker, and only the
//! landing hands the cached file to the desktop.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use rune::{Latest, TextEdit, Waker};

use super::archive::{Archive, OwnedExtraction, remove_created, stream_cached_entry};
use super::location::Location;
use super::sheets::{Sheet, SheetKind, batch_failure};

#[cfg(test)]
mod regression_tests;

/// What a failed extraction reopens its sheet with, if the window never moved:
/// the chosen rows, their name and the destination as typed, plus the extract
/// sheet generation the submit came from, so a landing can refuse to replace
/// a newer sheet opened while it ran.
pub(super) struct SheetSnapshot {
    pub(super) targets: Vec<String>,
    pub(super) name: String,
    pub(super) text: String,
    pub(super) generation: u64,
}

/// One sheet submit's work, owned for the trip to the worker: the location it
/// started in, where its entries land, the archive items it reads, and the
/// sheet to reopen if it fails while the window is still where it started.
pub(super) struct ExtractPlan {
    pub(super) origin: Location,
    pub(super) destination: PathBuf,
    pub(super) owned: OwnedExtraction,
    pub(super) sheet: SheetSnapshot,
}

/// One archived entry's trip to the cache folder a double-click opens.
pub(super) struct OpenPlan {
    pub(super) origin: Location,
    pub(super) file: PathBuf,
    pub(super) source: String,
    pub(super) target: PathBuf,
}

enum Job {
    Extract(ExtractPlan),
    Open(OpenPlan),
}

struct QueuedJob {
    generation: u64,
    kind: Job,
}

enum Outcome {
    Extracted {
        origin: Location,
        destination: PathBuf,
        sheet: SheetSnapshot,
        error: Option<String>,
    },
    Opened {
        origin: Location,
        target: PathBuf,
        error: Option<String>,
    },
}

/// A finished batch or cached open, with everything its landing spends.
struct Finished {
    generation: u64,
    outcome: Outcome,
}

/// Runs one owned extraction off the frame, stopping at its first failure
/// with the batch wording the synchronous loop reported.
/// The folder a destination reservation is keyed by: canonical, so two
/// spellings of one folder (typed differently at two submits) still meet.
fn reservation_key(path: &Path) -> PathBuf {
    crate::vfs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn run_owned(owned: OwnedExtraction) -> Option<String> {
    let (archive, entries) = Archive::from_owned_extraction(owned);
    let total = entries.len();
    for (done, (inner, to)) in entries.iter().enumerate() {
        if let Err(failure) = archive.write_entry(inner, to) {
            return Some(batch_failure(done, total, "Extracted", "", failure));
        }
    }
    None
}

/// Streams one entry to its cache file off the frame, clearing the partial
/// file a failed stream leaves, as the inline open did.
fn run_open(file: &Path, source: &str, target: &Path) -> Option<String> {
    if let Some(parent) = target.parent()
        && let Err(err) = crate::vfs::create_dir_all(parent)
    {
        return Some(err.to_string());
    }
    if let Err(error) = stream_cached_entry(file, source, target) {
        remove_created(target);
        return Some(error);
    }
    None
}

fn run(job: QueuedJob) -> Finished {
    let generation = job.generation;
    match job.kind {
        Job::Extract(plan) => {
            let ExtractPlan {
                origin,
                destination,
                owned,
                sheet,
            } = plan;
            let error = run_owned(owned);
            Finished {
                generation,
                outcome: Outcome::Extracted {
                    origin,
                    destination,
                    sheet,
                    error,
                },
            }
        }
        Job::Open(plan) => {
            let OpenPlan {
                origin,
                file,
                source,
                target,
            } = plan;
            let error = run_open(&file, &source, &target);
            Finished {
                generation,
                outcome: Outcome::Opened {
                    origin,
                    target,
                    error,
                },
            }
        }
    }
}

/// Batches in flight and queued behind them, one at a time on a `Latest`:
/// a request made while one is running waits here and starts only from the
/// landing that frees the slot.
#[derive(Default)]
pub(super) struct Extractor {
    jobs: Latest<Finished>,
    queued: VecDeque<QueuedJob>,
    // Bumped by every request, so each finished batch carries the number of
    // the request that started it and a landing can tell its own answer
    // from any other.
    generation: u64,
    /// The generation of the request this `Latest` currently holds, until
    /// its landing is taken. `None` is the only state in which a new
    /// request may start at once.
    active: Option<u64>,
    /// Destination names each pending extraction plan has claimed, by job
    /// generation: a queued (or still-running) plan has written nothing, or
    /// not everything, yet, so the next submit must number against these
    /// names, or two accepted plans pick the same name and the second fails
    /// its exclusive claim when it runs. Released as each job lands or is
    /// reaped; the disk claim in `write_entry` still guards external races.
    reserved: HashMap<u64, (PathBuf, HashSet<String>)>,
}

impl Extractor {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.jobs.set_waker(waker);
    }

    pub(super) fn request_extract(&mut self, plan: ExtractPlan) {
        self.enqueue(Job::Extract(plan));
    }

    pub(super) fn request_open(&mut self, plan: OpenPlan) {
        self.enqueue(Job::Open(plan));
    }

    fn enqueue(&mut self, kind: Job) {
        self.generation = self.generation.wrapping_add(1);
        if let Job::Extract(plan) = &kind {
            let names = plan
                .owned
                .entries
                .iter()
                .filter_map(|(_, to)| to.file_name())
                .map(|name| super::files::folded_name(&name.to_string_lossy()))
                .collect();
            self.reserved
                .insert(self.generation, (reservation_key(&plan.destination), names));
        }
        let job = QueuedJob {
            generation: self.generation,
            kind,
        };
        if self.active.is_some() {
            self.queued.push_back(job);
        } else {
            self.start(job);
        }
    }

    fn start(&mut self, job: QueuedJob) {
        self.active = Some(job.generation);
        self.jobs.request(job, run);
    }

    fn start_next(&mut self) {
        if self.active.is_none()
            && let Some(job) = self.queued.pop_front()
        {
            self.start(job);
        }
    }

    /// The folded destination names every pending extraction plan has
    /// already claimed in `destination`, for a new submit to number against.
    pub(super) fn reserved_names(&self, destination: &Path) -> HashSet<String> {
        let key = reservation_key(destination);
        self.reserved
            .values()
            .filter(|(folder, _)| *folder == key)
            .flat_map(|(_, names)| names.iter().cloned())
            .collect()
    }

    /// The landed batch, once, freeing the slot for the next queued one.
    fn take(&mut self) -> Option<Finished> {
        let finished = self.jobs.take()?;
        self.reserved.remove(&finished.generation);
        if self.active == Some(finished.generation) {
            self.active = None;
        }
        Some(finished)
    }

    /// Frees a slot whose worker settled with no answer (it panicked), so a
    /// queued batch behind a dead one still starts.
    fn reap_empty(&mut self) -> bool {
        let Some(generation) = self.active else {
            return false;
        };
        if self.jobs.is_busy() {
            return false;
        }
        self.reserved.remove(&generation);
        self.active = None;
        self.start_next();
        true
    }

    /// Whether a batch is running on its worker (landed-but-untaken does
    /// not count), so a test can wait the batches out.
    #[cfg(test)]
    fn worker_running(&self) -> bool {
        self.active.is_some() && self.jobs.is_pending()
    }

    /// Whether anything is running or queued, so a test can enquire.
    #[cfg(test)]
    pub(super) fn is_pending(&self) -> bool {
        self.active.is_some() || !self.queued.is_empty()
    }
}

impl super::App {
    /// Lands a finished extraction or cached open. An extraction the window
    /// still started lands where it always did — reload, and on failure the
    /// sheet back up with its error — while one it has moved away from
    /// keeps its effects only: the folder on screen reloads when it is the
    /// destination, and an error rides the deferred tag for the location left
    /// behind. The next queued batch starts either way.
    pub(super) fn land_extract(&mut self) -> bool {
        let Some(finished) = self.extractor.take() else {
            return self.extractor.reap_empty();
        };
        match finished.outcome {
            Outcome::Extracted {
                origin,
                destination,
                sheet,
                error,
            } => {
                if self.location() == origin {
                    match error {
                        Some(message) => {
                            self.reload();
                            // Reopen only if no newer sheet owns the UI: a sheet
                            // opened after this submit (generation moved on), or
                            // any sheet up now, keeps its rows and its typed
                            // destination; the failure shows as the banner.
                            if self.sheet.is_none()
                                && self.extract_sheet_generation == sheet.generation
                            {
                                self.reopen_extract_sheet(sheet, message);
                            } else {
                                self.error = Some(message);
                            }
                        }
                        None => {
                            self.reload();
                            self.clear_error();
                        }
                    }
                } else {
                    match &error {
                        Some(message) => {
                            self.defer_location_error(origin.clone(), message.clone());
                        }
                        None => self.clear_location_error(&origin),
                    }
                    if self.cwd == destination {
                        self.reload();
                    }
                }
            }
            Outcome::Opened {
                origin,
                target,
                error,
            } => {
                let report = match error {
                    Some(message) => Some(message),
                    None => super::paths::open_external(&target).err(),
                };
                match report {
                    Some(message) => {
                        if self.location() == origin {
                            self.error = Some(message);
                        } else {
                            self.defer_location_error(origin, message);
                        }
                    }
                    None => self.clear_location_error(&origin),
                }
            }
        }
        self.extractor.start_next();
        true
    }

    /// Puts a failed extraction's sheet back up where the submit left it,
    /// error showing and its destination field focused again, exactly as a
    /// synchronous failure left it.
    fn reopen_extract_sheet(&mut self, sheet: SheetSnapshot, message: String) {
        let mut edit = TextEdit::new(sheet.text);
        edit.focused = true;
        self.sheet = Some(Sheet {
            kind: SheetKind::Extract,
            targets: sheet.targets,
            name: sheet.name,
            edit,
            error: Some(message),
        });
    }

    /// Whether an extraction or cached open is in flight or queued.
    #[cfg(test)]
    pub(crate) fn is_extract_pending(&self) -> bool {
        self.extractor.is_pending()
    }

    /// Waits out every queued batch, landing each as the poll would.
    #[cfg(test)]
    pub(crate) fn settle_extract(&mut self) {
        loop {
            if self.extractor.worker_running() {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            if self.land_extract() {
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
    use std::fs;
    use std::io::Write;

    fn zip_folder(dir: &Path, count: usize) -> PathBuf {
        let path = dir.join("many.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for i in 0..count {
            writer
                .start_file(
                    format!("folder/file{i:03}.txt"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
        path
    }

    fn extract_folder(app: &mut super::super::App, out: &Path) {
        app.select_id("f:folder");
        app.begin_extract();
        app.sheet
            .as_mut()
            .expect("the extract sheet opens")
            .edit
            .replace_text(out.display().to_string());
        app.submit_sheet(&mut rune::Tx::default());
    }

    #[test]
    fn an_extract_submit_returns_before_the_worker_lands() {
        let dir = tempfile::tempdir().unwrap();
        let archive = zip_folder(dir.path(), 200);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
        app.settle_scan();
        app.open_archive(archive);

        extract_folder(&mut app, &out);

        assert!(
            app.is_extract_pending(),
            "the submit handed the batch to the worker, not to this frame"
        );
        assert!(app.sheet.is_none(), "the sheet closes at the submit");
        app.settle_extract();
        assert!(!app.is_extract_pending(), "the landing took the batch");
        assert!(app.sheet.is_none(), "a landed extraction reopens nothing");
        assert_eq!(app.error, None, "the worker reported no failure");
        assert_eq!(
            fs::read_dir(out.join("folder")).unwrap().count(),
            200,
            "the worker wrote every entry"
        );
        assert_eq!(
            fs::read_to_string(out.join("folder").join("file042.txt")).unwrap(),
            "x"
        );
    }

    #[test]
    fn an_extraction_landing_after_navigation_keeps_its_effects_only() {
        let dir = tempfile::tempdir().unwrap();
        let archive = zip_folder(dir.path(), 50);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let mut app = super::super::App::open_with(dir.path().to_path_buf(), Settings::default());
        app.settle_scan();
        app.open_archive(archive);
        extract_folder(&mut app, &out);
        assert!(app.is_extract_pending(), "the batch is the worker's");

        app.navigate(elsewhere.clone());
        app.settle_extract();

        assert_eq!(app.cwd, elsewhere, "still in the folder navigated to");
        assert_eq!(app.error, None, "no banner from the folder left behind");
        assert!(app.sheet.is_none(), "no sheet over the folder left behind");
        assert_eq!(
            fs::read_dir(out.join("folder")).unwrap().count(),
            50,
            "the extraction landed beside the archive anyway"
        );
    }
}
