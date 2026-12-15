use super::extract::remove_created;
use super::{Archive, is_archive};
use crate::app::{App, Location, Preview};
use crate::vfs as fs;
use rune::Image;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

impl Archive {
    /// Whether the entries in memory still describe the file at `file` right now:
    /// the stamp check `show_archive_location` re-runs after a parse, before it
    /// commits to the destination, so a file swapped in during the parse is
    /// caught there rather than by a check after the commit.
    pub(super) fn still_fresh(&self) -> bool {
        self.is_fresh()
    }
}

impl App {
    /// The row's path inside the open archive, or None when the row is a folder on disk.
    pub(crate) fn archive_inner(&self, path: &Path) -> Option<String> {
        let archive = self.archive.as_ref()?;
        let rest = path.strip_prefix(&archive.file).ok()?;
        if rest.as_os_str().is_empty() {
            return Some(String::new());
        }
        Some(rest.to_string_lossy().replace('\\', "/"))
    }

    /// Opens a row that names an archive, or an entry inside the open one. `false` leaves the row
    /// to the app's ordinary open: a folder to navigate, a file to the desktop.
    pub(crate) fn open_archived_entry(&mut self, path: &Path, is_dir: bool) -> bool {
        if let Some(inner) = self.archive_inner(path) {
            if is_dir {
                let file = self.archive.as_ref().map(|archive| archive.file.clone());
                if let Some(file) = file {
                    self.navigate_archive(file, inner);
                }
            } else if let Err(error) = self.open_archived(&inner) {
                self.error = Some(error);
            }
            return true;
        }
        if !is_dir && is_archive(path) {
            self.open_archive(path.to_path_buf());
            return true;
        }
        false
    }

    /// Shows an archive's root as a folder.
    pub(crate) fn open_archive(&mut self, file: PathBuf) {
        self.show_archive_location(Location::Archive {
            file,
            inner: String::new(),
        });
    }

    /// Shows a folder inside an archive.
    pub(crate) fn navigate_archive(&mut self, file: PathBuf, inner: String) {
        self.show_archive_location(Location::Archive { file, inner });
    }

    /// Shows an archive location only once it opens: the archive is parsed before the
    /// location is pushed, so a corrupt archive reports its error without entering the
    /// history (or truncating the forward steps) as if the window had gone there.
    fn show_archive_location(&mut self, location: Location) {
        if self.location() == location {
            self.reload();
            return;
        }
        if let Location::Archive { file, inner } = &location {
            // The destination archive is prepared here, before anything commits
            // to it — not parked into `self.archive` or retargeted in place for
            // `show` to check again after the push. The archive already in
            // memory, when it is this file, serves the new folder once it is
            // known to still read; a different (or no) archive is opened into a
            // local. Either way the prepared archive is freshness-checked once
            // more after its parse, still before the retarget, the push (and the
            // Forward steps it truncates) or the showing: a file corrupted or
            // replaced while it was being read re-reads here and fails here,
            // leaving the location on screen, the parked archive and the history
            // exactly where they were, as a failed fresh open always has. Only
            // then is the prepared archive passed to `show_prepared`, which
            // lists from it without repeating the check after the commit. Fresh
            // items cost stamp checks and no parse; a moved stamp re-reads once,
            // here, instead of in the showing below.
            let parked_here = self
                .archive
                .as_ref()
                .is_some_and(|parked| parked.file == *file);
            let prepared = if parked_here {
                let parked = self.archive.as_mut().expect("checked parked above");
                let previous_inner = parked.inner.clone();
                let checked = parked
                    .ensure_fresh()
                    .and_then(|()| {
                        if parked.still_fresh() {
                            Ok(())
                        } else {
                            parked.ensure_fresh()
                        }
                    })
                    .and_then(|()| {
                        if parked.still_fresh() {
                            Ok(())
                        } else {
                            Err("the archive changed while it was opening".to_owned())
                        }
                    });
                if let Err(error) = checked {
                    parked.inner = previous_inner;
                    self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
                    return;
                }
                parked.retarget(file, inner);
                self.archive.take().expect("checked parked above")
            } else {
                let mut opened = match Archive::open(file.clone(), inner.clone()) {
                    Ok(opened) => opened,
                    Err(error) => {
                        self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
                        return;
                    }
                };
                let checked = if opened.still_fresh() {
                    Ok(())
                } else {
                    opened.ensure_fresh().and_then(|()| {
                        if opened.still_fresh() {
                            Ok(())
                        } else {
                            Err("the archive changed while it was opening".to_owned())
                        }
                    })
                };
                if let Err(error) = checked {
                    self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
                    return;
                }
                opened
            };
            self.push(location.clone());
            self.show_prepared(location, prepared);
            return;
        }
        self.push(location.clone());
        self.show(location, None);
    }

    /// The inspector's preview of an entry inside the open archive that is answered from
    /// what is already in memory: a folder's entry count, and a picture, whose bytes are
    /// decoded on the preview worker (`archived_picture`). A text entry's bytes are read
    /// on the reader worker instead — `row_preview` queues them through
    /// `archived_text_source` and `archived_preview_bytes`, so selecting a row reads
    /// nothing here.
    pub(crate) fn archived_preview(
        &mut self,
        inner: &str,
        is_dir: bool,
        is_image: bool,
        is_apk: bool,
    ) -> Option<Preview> {
        let archive = self.archive.as_ref()?;
        if is_dir {
            return Some(Preview::Folder(Some(archive.children(inner))));
        }
        if is_image || is_apk {
            return Some(Preview::Image);
        }
        None
    }

    /// Where an archived text entry's bytes are read from, for the reader worker: the
    /// archive file, the entry's name as the archive itself stored it, and the size the
    /// listing carries. Looking them up touches only the entries already in memory.
    pub(crate) fn archived_text_source(&self, inner: &str) -> Option<(PathBuf, String, u64)> {
        let archive = self.archive.as_ref()?;
        let item = archive.file_item(inner)?;
        Some((archive.file.clone(), item.source.clone(), item.size))
    }

    /// Asks the preview worker for an archived picture: the key names the archive file and
    /// the entry inside it, and the worker fetches and decodes the bytes there. Nothing is
    /// read on this thread, and an entry past the fetch limit is refused by the worker from
    /// its size, before the archive is opened.
    pub(crate) fn archived_picture(
        &mut self,
        path: &Path,
        inner: &str,
        modified: Option<SystemTime>,
        size: u64,
    ) -> Result<Option<Image>, String> {
        let archive = self.archive.as_ref().ok_or("No archive is open.")?;
        let Some(source) = archive.source_of(inner) else {
            return Err(format!("“{inner}” is no longer in the archive."));
        };
        let file = archive.file.clone();
        Ok(self
            .previews
            .request_archive(path, modified, size, &file, source))
    }

    /// Extracts one entry to the cache folder and hands it to the desktop, the way a file
    /// manager opens a file that lives inside an archive.
    pub(crate) fn open_archived(&mut self, inner: &str) -> Result<(), String> {
        let archive = self.archive.as_ref().ok_or("No archive is open.")?;
        let file = archive.file.clone();
        let mut target = extracted_dir(&file);
        for part in inner.split('/').filter(|part| !part.is_empty()) {
            target.push(part);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        if let Err(error) = archive.stream_entry_to_file(inner, &target) {
            remove_created(&target);
            return Err(error);
        }
        crate::app::paths::open_external(&target)
    }

    /// A folder's size inside the archive, read from the entries already in memory.
    pub(crate) fn archive_size(&mut self, inner: &str) -> Option<(u64, usize)> {
        self.archive.as_ref().map(|archive| archive.total(inner))
    }
}

/// Where an archive's entry is extracted, one folder per archive so two packages with the same
/// inner name never overwrite each other.
fn extracted_dir(file: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    let name = file
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    std::env::temp_dir()
        .join("sheath-archives")
        .join(format!("{:016x}-{name}", hasher.finish()))
}
