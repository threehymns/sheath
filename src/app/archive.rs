//! Archives opened as folders, the way File Explorer shows a .zip's contents.
//!
//! Only the shapes the app already carries a reader for are browsed: ZIP (and an APK, which is a
//! ZIP too) and tar, plain or gzip-compressed. A 7z or a rar has no reader in the tree, so it
//! still opens with whichever app owns it.
//!
//! Every entry is read once when the archive opens, so listing, sorting and filtering one cost
//! no more than a folder's; an entry's bytes are read out of the archive only when it is
//! previewed or opened. Folders are made from the entry names, so an archive that carries no
//! directory entries still browses as a tree.
//!
//! An archive is read-only. Its rows carry a path that runs through the archive file, which no
//! write follows, so the commands that would change something stop with a sentence instead, and
//! the archive's folders are never drop targets. Extracting an entry writes beside the archive,
//! never in it, and is the one write the read-only rule allows.

use super::entry::preview_bytes;
use super::{App, Entry, Location, PREVIEW_LIMIT, Preview};
use crate::vfs as fs;
use rune::Image;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The most an archived entry's bytes a preview will fetch into memory. It matches the
/// picture decoders' own allocation cap: beyond it the decode would fail anyway, so the
/// worker refuses the entry from its size alone, before opening the archive.
pub(super) const MAX_ARCHIVE_PREVIEW_BYTES: u64 = 256 * 1024 * 1024;

/// The archive shapes this app browses.
pub(super) fn is_archive(path: &Path) -> bool {
    matches!(kind(path), Some(Format::Zip | Format::Tar(_)))
}

enum Format {
    Zip,
    Tar(bool),
}

/// The archive's format, from its name. `.tar.gz` is checked before the extension, which only
/// sees the `.gz`.
fn kind(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return Some(Format::Tar(true));
    }
    if name.ends_with(".tar") {
        return Some(Format::Tar(false));
    }
    match path
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "zip" | "apk" => Some(Format::Zip),
        _ => None,
    }
}

pub(super) struct Archive {
    pub(super) file: PathBuf,
    /// The folder inside the archive on screen, empty at its root.
    pub(super) inner: String,
    items: Vec<Item>,
}

struct Item {
    // The entry's path inside the archive, with `/` separators and no `./` or `..` parts.
    inner: String,
    name: String,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    // The unix permission bits the archive carries, when it carries any: applied to an
    // extracted file so an executable stays executable.
    mode: Option<u32>,
    // Whether the archive itself lists this path, as opposed to a folder synthesized from a
    // deeper entry's name. Only a listed path can be a duplicate.
    explicit: bool,
    // The name the archive itself uses, which a read looks the entry up by. A synthesized
    // folder has none.
    source: String,
    // Where a symlink entry points, exactly as stored. Such an entry is extracted as a link,
    // after every regular file, so no later entry can write through it.
    symlink_target: Option<String>,
    // Where a hardlink entry points inside the archive (normalized), materialized on
    // extraction as a copy of the already-extracted target when there is one.
    hardlink_target: Option<String>,
}

impl Archive {
    pub(super) fn open(file: PathBuf, inner: String) -> Result<Archive, String> {
        let items = read_items(&file)?;
        let inner = normalize(&inner);
        Ok(Archive { file, inner, items })
    }

    /// Reads the archive again, keeping the folder on screen when it is still there. This is what
    /// Refresh does, so an archive that changed under the window shows its new entries.
    pub(super) fn refresh(&mut self) -> Result<(), String> {
        self.items = read_items(&self.file)?;
        if !self.inner.is_empty() && !self.items.iter().any(|item| item.inner == self.inner) {
            self.inner.clear();
        }
        Ok(())
    }

    /// The folder above the one on screen, or None at the archive's root.
    pub(super) fn parent(&self) -> Option<String> {
        if self.inner.is_empty() {
            return None;
        }
        Some(match self.inner.rsplit_once('/') {
            Some((parent, _)) => parent.to_owned(),
            None => String::new(),
        })
    }

    /// The rows for the folder on screen: its immediate children, folders and files alike.
    pub(super) fn listing(&self) -> Vec<Entry> {
        let prefix = if self.inner.is_empty() {
            String::new()
        } else {
            format!("{}/", self.inner)
        };
        self.items
            .iter()
            .filter_map(|item| {
                let rest = item.inner.strip_prefix(&prefix)?;
                if rest.is_empty() || rest.contains('/') {
                    return None;
                }
                Some(Entry::archived(
                    self.file.join(&item.inner),
                    item.name.clone(),
                    item.is_dir,
                    item.size,
                    item.modified,
                    None,
                ))
            })
            .collect()
    }

    /// Every entry named like `query` in the folder on screen and below it, relative folders
    /// carried as a disk search carries them. The items are already in memory, so an archive
    /// search is a filter, not a walk — and it reaches as deep as the folder search does.
    pub(super) fn search(
        &self,
        query: &str,
        limit: usize,
        show_hidden: bool,
    ) -> super::scan::Found {
        let prefix = if self.inner.is_empty() {
            String::new()
        } else {
            format!("{}/", self.inner)
        };
        let mut entries = Vec::new();
        let mut truncated = false;
        for item in &self.items {
            let Some(rest) = item.inner.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() || !item.name.to_lowercase().contains(query) {
                continue;
            }
            // A match under a hidden folder is hidden itself, however plain its leaf name
            // reads — the listing filter only sees the leaf, so the search must skip it
            // here, as the disk walk never visits a hidden folder when they are off.
            if !show_hidden
                && rest
                    .split('/')
                    .any(|part| part.starts_with('.') && part != "." && part != "..")
            {
                continue;
            }
            if entries.len() >= limit {
                truncated = true;
                break;
            }
            let relative = match rest.rsplit_once('/') {
                Some((folder, _)) if !folder.is_empty() => Some(folder.to_owned()),
                _ => None,
            };
            entries.push(Entry::archived(
                self.file.join(&item.inner),
                item.name.clone(),
                item.is_dir,
                item.size,
                item.modified,
                relative,
            ));
        }
        super::scan::Found { entries, truncated }
    }

    /// How many items the folder holds, for the inspector's folder preview.
    pub(super) fn children(&self, inner: &str) -> usize {
        let prefix = if inner.is_empty() {
            String::new()
        } else {
            format!("{inner}/")
        };
        self.items
            .iter()
            .filter(|item| {
                item.inner
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
            })
            .count()
    }

    /// The entry's uncompressed size, or None when the name is not a file in here.
    fn size_of(&self, inner: &str) -> Option<u64> {
        self.items
            .iter()
            .find(|item| item.inner == inner && !item.is_dir)
            .map(|item| item.size)
    }

    /// The name the archive itself stored the entry under, for a read by name on a worker.
    /// Looking it up here touches only the entries already in memory; the bytes are fetched
    /// where the lookup's answer is used, off the frame thread.
    pub(super) fn source_of(&self, inner: &str) -> Option<String> {
        self.items
            .iter()
            .find(|item| item.inner == inner && !item.is_dir)
            .map(|item| item.source.clone())
    }

    /// Every file below `inner`, as a folder's size reads: their bytes, and how many items
    /// (folders and files) it took to hold them.
    pub(super) fn total(&self, inner: &str) -> (u64, usize) {
        let prefix = if inner.is_empty() {
            String::new()
        } else {
            format!("{inner}/")
        };
        let mut bytes = 0;
        let mut items = 0;
        for item in &self.items {
            if !item.inner.starts_with(&prefix) || item.inner == inner {
                continue;
            }
            items += 1;
            if !item.is_dir {
                bytes += item.size;
            }
        }
        (bytes, items)
    }

    /// Writes the entry at `inner` out to `to`: the file itself, or for a folder the folder
    /// and everything below it, relative paths kept. Entry names were normalized when the
    /// archive was read (no `..` parts), so nothing written escapes `to`. Regular content
    /// lands first, then hardlinks materialize from what landed, then symlinks are created
    /// last, so nothing writes through a link this extraction made. A write that fails
    /// halfway removes the tree it made for this entry; links that could not be made are
    /// reported as one skipped count in the error, with the rest left in place.
    pub(super) fn write_entry(&self, inner: &str, to: &Path) -> Result<(), String> {
        let existed = fs::lexists(to);
        match self.write_entry_inner(inner, to) {
            Ok(0) => Ok(()),
            Ok(skipped) => Err(format!(
                "Extracted “{}”, but {skipped} link(s) were skipped.",
                to.display()
            )),
            Err(error) => {
                if !existed {
                    remove_created(to);
                }
                Err(error)
            }
        }
    }

    /// [`write_entry`](Self::write_entry)'s work, returning how many links were skipped.
    fn write_entry_inner(&self, inner: &str, to: &Path) -> Result<usize, String> {
        let item = self
            .items
            .iter()
            .find(|item| item.inner == inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        if item.symlink_target.is_some() || item.hardlink_target.is_some() || !item.is_dir {
            if let Some(target) = &item.symlink_target {
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
                }
                return Ok(create_symlink(target, to)? as usize);
            }
            if item.hardlink_target.is_some() {
                // Extracting the link alone extracts nothing it could copy from.
                return Ok(1);
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
            }
            self.stream_entry_to_file(inner, to)?;
            apply_metadata(to, item.mode, item.modified)?;
            return Ok(0);
        }
        fs::create_dir_all(to)
            .map_err(|err| format!("Couldn’t create “{}”: {err}", to.display()))?;
        let mut folders: Vec<(PathBuf, Option<u32>, Option<SystemTime>)> =
            vec![(to.to_path_buf(), item.mode, item.modified)];
        let prefix = format!("{inner}/");
        let mut hardlinks: Vec<&Item> = Vec::new();
        let mut symlinks: Vec<&Item> = Vec::new();
        for sub in &self.items {
            let Some(rel) = sub.inner.strip_prefix(&prefix) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let target = to.join(rel);
            if sub.symlink_target.is_some() {
                symlinks.push(sub);
            } else if sub.hardlink_target.is_some() {
                hardlinks.push(sub);
            } else if sub.is_dir {
                fs::create_dir_all(&target)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", target.display()))?;
                folders.push((target, sub.mode, sub.modified));
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
                }
                self.stream_entry_to_file(&sub.inner, &target)?;
                apply_metadata(&target, sub.mode, sub.modified)?;
            }
        }
        let mut skipped = 0;
        for sub in hardlinks {
            let rel = sub.inner.strip_prefix(&prefix).unwrap_or_default();
            let dest = to.join(rel);
            let target_inner = sub.hardlink_target.as_deref().unwrap_or_default();
            let Some(target_rel) = target_inner.strip_prefix(&prefix) else {
                skipped += 1;
                continue;
            };
            let source = to.join(target_rel);
            // Only a regular file this extraction made may be copied from: a link (none
            // exist yet) or a folder is not its content.
            if target_rel.is_empty() || !fs::is_file(&source) || fs::is_symlink(&source) {
                skipped += 1;
                continue;
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
            }
            fs::copy(&source, &dest)
                .map_err(|err| format!("Couldn’t write “{}”: {err}", dest.display()))?;
            apply_metadata(&dest, sub.mode, sub.modified)?;
        }
        for sub in &symlinks {
            let rel = sub.inner.strip_prefix(&prefix).unwrap_or_default();
            let dest = to.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
            }
            if create_symlink(sub.symlink_target.as_deref().unwrap_or_default(), &dest)? {
                skipped += 1;
            }
        }
        // Folder times and modes land deepest-first, after everything below them: writing
        // a child would move its folder's time, and a folder mode without write access
        // would refuse the children it still has to take.
        folders.sort_by_key(|(path, _, _)| std::cmp::Reverse(path.components().count()));
        for (path, mode, modified) in &folders {
            apply_metadata(path, *mode, *modified)?;
        }
        Ok(skipped)
    }

    /// Streams one entry's bytes to `to` in bounded chunks, however large the entry
    /// declares itself: the declared size is checked against what arrived, but no total
    /// cap is imposed, so a large entry extracts without ever being held whole in memory.
    fn stream_entry_to_file(&self, inner: &str, to: &Path) -> Result<(), String> {
        let source = self
            .source_of(inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        match kind(&self.file) {
            Some(Format::Zip) => stream_zip_entry(&self.file, &source, to),
            Some(Format::Tar(gz)) => stream_tar_entry(&self.file, gz, &source, to),
            None => Err("That file is not an archive.".into()),
        }
    }
}

impl App {
    /// The row's path inside the open archive, or None when the row is a folder on disk.
    pub(super) fn archive_inner(&self, path: &Path) -> Option<String> {
        let archive = self.archive.as_ref()?;
        let rest = path.strip_prefix(&archive.file).ok()?;
        if rest.as_os_str().is_empty() {
            return Some(String::new());
        }
        Some(rest.to_string_lossy().replace('\\', "/"))
    }

    /// Opens a row that names an archive, or an entry inside the open one. `false` leaves the row
    /// to the app's ordinary open: a folder to navigate, a file to the desktop.
    pub(super) fn open_archived_entry(&mut self, path: &Path, is_dir: bool) -> bool {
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
    pub(super) fn navigate_archive(&mut self, file: PathBuf, inner: String) {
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
        if let Location::Archive { file, inner } = &location
            && let Err(error) = Archive::open(file.clone(), inner.clone())
        {
            self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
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
    pub(super) fn archived_preview(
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
    pub(super) fn archived_text_source(&self, inner: &str) -> Option<(PathBuf, String, u64)> {
        let archive = self.archive.as_ref()?;
        Some((
            archive.file.clone(),
            archive.source_of(inner)?,
            archive.size_of(inner)?,
        ))
    }

    /// Asks the preview worker for an archived picture: the key names the archive file and
    /// the entry inside it, and the worker fetches and decodes the bytes there. Nothing is
    /// read on this thread, and an entry past the fetch limit is refused by the worker from
    /// its size, before the archive is opened.
    pub(super) fn archived_picture(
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
    pub(super) fn open_archived(&mut self, inner: &str) -> Result<(), String> {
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
        super::paths::open_external(&target)
    }

    /// A folder's size inside the archive, read from the entries already in memory.
    pub(super) fn archive_size(&mut self, inner: &str) -> Option<(u64, usize)> {
        self.archive.as_ref().map(|archive| archive.total(inner))
    }
}

/// Creates the symlink at `to` pointing exactly where the archive stored it, or reports
/// the link skipped (`true`) where the platform cannot make one.
#[cfg(unix)]
fn create_symlink(target: &str, to: &Path) -> Result<bool, String> {
    std::os::unix::fs::symlink(target, to)
        .map(|()| false)
        .map_err(|err| format!("Couldn’t create “{}”: {err}", to.display()))
}

#[cfg(not(unix))]
fn create_symlink(_target: &str, _to: &Path) -> Result<bool, String> {
    Ok(true)
}

/// Removes the tree an extraction made at `to` after a failed write, best effort: a link
/// or a file goes by remove_file, a folder with everything below it.
fn remove_created(to: &Path) {
    let _ = if fs::is_symlink(to) || !fs::is_dir(to) {
        fs::remove_file(to)
    } else {
        fs::remove_dir_all(to)
    };
}

/// Stamps a modified time as the copy code in `files` does: a write-open first, and a
/// read-open as the fallback a folder (never write-openable) or a read-only file needs.
fn stamp_modified(to: &Path, modified: SystemTime) -> Result<(), String> {
    let times = fs::FileTimes::new().set_modified(modified);
    let file = match fs::OpenOptions::new().write(true).open(to) {
        Ok(file) => file,
        Err(_) => {
            File::open(to).map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?
        }
    };
    file.set_times(times)
        .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))
}

/// Restores an extracted file's unix mode and modified time, the way the archive carried them.
/// The time is set while the file is still writable, before a read-only mode lands on it.
#[cfg(unix)]
fn apply_metadata(
    to: &Path,
    mode: Option<u32>,
    modified: Option<SystemTime>,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(modified) = modified {
        stamp_modified(to, modified)?;
    }
    // A folder the archive carried no mode for keeps the one creation gave it; the file
    // default would strip its execute bit.
    let is_dir = fs::metadata(to).is_ok_and(|meta| meta.is_dir());
    let mode = mode.map(|mode| mode & 0o777).filter(|mode| *mode != 0);
    let Some(mode) = mode.or(if is_dir { None } else { Some(0o644) }) else {
        return Ok(());
    };
    fs::set_permissions(to, fs::Permissions::from_mode(mode))
        .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))
}

#[cfg(not(unix))]
fn apply_metadata(
    to: &Path,
    _mode: Option<u32>,
    modified: Option<SystemTime>,
) -> Result<(), String> {
    if let Some(modified) = modified {
        stamp_modified(to, modified)?;
    }
    Ok(())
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

fn read_items(file: &Path) -> Result<Vec<Item>, String> {
    match kind(file).ok_or_else(|| "that file is not an archive".to_owned())? {
        Format::Zip => zip_items(file),
        Format::Tar(gz) => tar_items(file, gz),
    }
}

fn zip_items(file: &Path) -> Result<Vec<Item>, String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    // The reader folds exact-name repeats into one entry, so the repetition itself is all it
    // can still report; names that only collide once normalized are caught by `add` instead.
    if archive.has_duplicate_names() {
        return Err("duplicate entry in archive".into());
    }
    let mut items = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|err| err.to_string())?;
        let name = entry.name().map_err(|err| err.to_string())?.into_owned();
        let modified = entry.last_modified().and_then(zip_time);
        let mode = entry.unix_mode();
        let size = entry.size();
        let dir_named = entry.is_dir();
        // A symlink's unix file-type bits mark it, and its target is its content.
        let symlink_target = if mode.is_some_and(|mode| mode & 0o170000 == 0o120000) {
            let mut bytes = Vec::new();
            (&mut entry)
                .take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|err| err.to_string())?;
            if bytes.len() > 1024 * 1024 {
                return Err("a symlink target in the archive is implausibly long".into());
            }
            Some(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            None
        };
        add(
            &mut items,
            &name,
            dir_named && symlink_target.is_none(),
            size,
            modified,
            mode,
            Links {
                symlink: symlink_target,
                hardlink: None,
            },
        )?;
    }
    Ok(items.into_values().collect())
}

fn tar_items(file: &Path, gz: bool) -> Result<Vec<Item>, String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let mut items = BTreeMap::new();
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        let name = path.to_string_lossy().into_owned();
        let header = entry.header();
        let is_dir = header.entry_type().is_dir();
        let size = header.size().unwrap_or(0);
        let mode = header.mode().ok();
        let modified = header
            .mtime()
            .ok()
            .map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
        let link_name = header
            .link_name()
            .ok()
            .flatten()
            .map(|path| path.to_string_lossy().into_owned());
        let (symlink_target, hardlink_target) = match header.entry_type() {
            tar::EntryType::Symlink => (Some(link_name.unwrap_or_default()), None),
            tar::EntryType::Link => (None, Some(normalize(&link_name.unwrap_or_default()))),
            _ => (None, None),
        };
        add(
            &mut items,
            &name,
            is_dir,
            size,
            modified,
            mode,
            Links {
                symlink: symlink_target,
                hardlink: hardlink_target,
            },
        )?;
    }
    Ok(items.into_values().collect())
}

/// Where a link entry points, as its format stored it: a symlink's target verbatim, a
/// hardlink's target normalized inside the archive.
struct Links {
    symlink: Option<String>,
    hardlink: Option<String>,
}

/// Files an entry under its normalized name, adding the folders its path passes through. Two
/// entries the archive itself lists under one normalized path are a duplicate and fail the
/// open — silently keeping the first would hide one of them. A folder synthesized from a
/// deeper entry's name is not a listing, so the archive's own directory entry for it simply
/// takes its place.
fn add(
    items: &mut BTreeMap<String, Item>,
    name: &str,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    mode: Option<u32>,
    links: Links,
) -> Result<(), String> {
    let Links {
        symlink: symlink_target,
        hardlink: hardlink_target,
    } = links;
    let inner = normalize(name);
    if inner.is_empty() {
        return Ok(());
    }
    let mut parts: Vec<&str> = inner.split('/').collect();
    let leaf = parts.pop().unwrap_or_default().to_owned();
    let mut path = String::new();
    for part in parts {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(part);
        if items.get(&path).is_some_and(|item| !item.is_dir) {
            return Err(format!("duplicate entry “{path}”"));
        }
        items.entry(path.clone()).or_insert_with(|| Item {
            inner: path.clone(),
            name: part.to_owned(),
            is_dir: true,
            size: 0,
            modified,
            mode: None,
            explicit: false,
            source: String::new(),
            symlink_target: None,
            hardlink_target: None,
        });
    }
    if let Some(existing) = items.get(&inner) {
        if existing.explicit || !existing.is_dir || !is_dir {
            return Err(format!("duplicate entry “{inner}”"));
        }
        let existing = items
            .get_mut(&inner)
            .expect("the synthesized folder just found");
        existing.explicit = true;
        if modified.is_some() {
            existing.modified = modified;
        }
        if mode.is_some() {
            existing.mode = mode;
        }
        return Ok(());
    }
    items.insert(
        inner.clone(),
        Item {
            inner,
            name: leaf,
            is_dir,
            size: if is_dir { 0 } else { size },
            modified,
            mode,
            explicit: true,
            source: if is_dir {
                String::new()
            } else {
                name.to_owned()
            },
            symlink_target,
            hardlink_target,
        },
    );
    Ok(())
}

/// An archive's own path, with `/` separators and no `.` or `..` parts. An absolute path loses
/// its root, so an entry can never name a place outside the archive; a Windows drive (`C:` in
/// `C:\foo` or `C:/foo`) loses its drive the same way, so no part starts with one.
fn normalize(name: &str) -> String {
    let name = name.replace('\\', "/");
    let mut parts = Vec::new();
    for part in name.split('/') {
        // A drive component is only a drive while nothing has been kept yet: past that, a
        // `C:`-shaped part is an ordinary folder name.
        let part = if parts.is_empty()
            && part.len() >= 2
            && part.as_bytes()[0].is_ascii_alphabetic()
            && part.as_bytes()[1] == b':'
        {
            &part[2..]
        } else {
            part
        };
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn open_reader(file: &Path, gz: bool) -> Result<Box<dyn Read>, String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    if gz {
        Ok(Box::new(flate2::read::GzDecoder::new(handle)))
    } else {
        Ok(Box::new(handle))
    }
}

/// One entry's bytes by the name the archive stored it under, read up to `limit` bytes: the
/// header's own size refuses an oversized entry before its data is touched, and the read stops
/// one byte past the limit so an entry that lies about its size still cannot fill memory. For
/// a tar this still scans from the archive's start to reach the entry — on the preview worker
/// that is time off the frame thread, which is where previews fetch.
pub(super) fn read_entry_bounded(file: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    match kind(file) {
        Some(Format::Zip) => read_zip_bounded(file, name, limit),
        Some(Format::Tar(gz)) => read_tar_bounded(file, gz, name, limit),
        None => Err("That file is not an archive.".into()),
    }
}

/// The text preview of one archived entry, read on a worker. Its listed size refuses an
/// oversized entry as a file on disk is refused from its metadata, and the bounded read
/// stops at the same limit, so an entry that grew past it previews nothing.
pub(super) fn archived_preview_bytes(file: &Path, source: &str, size: u64) -> Option<Preview> {
    if size > PREVIEW_LIMIT {
        return Some(Preview::TooLarge);
    }
    let bytes = read_entry_bounded(file, source, PREVIEW_LIMIT).ok()?;
    Some(preview_bytes(&bytes))
}

fn too_large(limit: u64) -> String {
    format!(
        "That entry is larger than {} and will not be read whole.",
        crate::format::size(limit)
    )
}

fn read_zip_bounded(file: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    if entry.size() > limit {
        return Err(too_large(limit));
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    (&mut entry)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large(limit));
    }
    Ok(bytes)
}

fn read_tar_bounded(file: &Path, gz: bool, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        if normalize(&path.to_string_lossy()) != normalize(name) {
            continue;
        }
        let declared = entry.header().size().unwrap_or(0);
        if declared > limit {
            return Err(too_large(limit));
        }
        let mut bytes = Vec::with_capacity(declared as usize);
        (&mut entry)
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        if bytes.len() as u64 > limit {
            return Err(too_large(limit));
        }
        return Ok(bytes);
    }
    Err(format!("“{name}” is no longer in the archive."))
}

/// Copies `reader` to `out` in bounded chunks, checking the bytes that arrived against the
/// size the archive declared (`None` where a format declares no comparable size, as a
/// sparse tar entry's stored size is not the size its data expands to).
fn copy_entry_chunks<R: Read>(
    reader: &mut R,
    out: &mut File,
    declared: Option<u64>,
    to: &Path,
) -> Result<(), String> {
    let mut written = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                written += read as u64;
                out.write_all(&buf[..read])
                    .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
            }
            Err(err) => return Err(err.to_string()),
        }
    }
    if let Some(declared) = declared
        && written != declared
    {
        return Err(format!(
            "“{}” ended early: {written} of {declared} bytes arrived.",
            to.display()
        ));
    }
    Ok(())
}

fn stream_zip_entry(file: &Path, name: &str, to: &Path) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    let declared = entry.size();
    let mut out =
        File::create(to).map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
    copy_entry_chunks(&mut entry, &mut out, Some(declared), to)
}

fn stream_tar_entry(file: &Path, gz: bool, name: &str, to: &Path) -> Result<(), String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        if normalize(&path.to_string_lossy()) != normalize(name) {
            continue;
        }
        let declared = entry.header().size().unwrap_or(0);
        let declared = if entry.header().entry_type() == tar::EntryType::GNUSparse {
            None
        } else {
            Some(declared)
        };
        let mut out =
            File::create(to).map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
        return copy_entry_chunks(&mut entry, &mut out, declared, to);
    }
    Err(format!("“{name}” is no longer in the archive."))
}

/// A ZIP's DOS timestamp, read as UTC. The format carries no zone, so this is as close as the
/// entry gets to an instant.
fn zip_time(time: zip::DateTime) -> Option<SystemTime> {
    let date = chrono::NaiveDate::from_ymd_opt(
        time.year() as i32,
        time.month() as u32,
        time.day() as u32,
    )?;
    let clock = chrono::NaiveTime::from_hms_opt(
        time.hour() as u32,
        time.minute() as u32,
        time.second() as u32,
    )?;
    Some(
        chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(
            chrono::NaiveDateTime::new(date, clock),
            chrono::Utc,
        )
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("sheath-{}-{name}", std::process::id()))
    }

    #[test]
    fn an_entry_past_the_limit_is_refused_from_its_declared_size() {
        let zip_path = temp("bounded.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            writer
                .start_file("big.bin", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&[7u8; 100]).unwrap();
            writer.finish().unwrap();
        }
        let refused = read_entry_bounded(&zip_path, "big.bin", 10)
            .expect_err("a 100-byte entry does not fit a 10-byte limit");
        assert!(refused.contains("larger"), "{refused}");
        assert_eq!(
            read_entry_bounded(&zip_path, "big.bin", 100).unwrap().len(),
            100,
            "at the limit it reads whole"
        );
        std::fs::remove_file(&zip_path).ok();

        let tar_path = temp("bounded.tar");
        {
            let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
            let mut header = tar::Header::new_gnu();
            header.set_size(100);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "big.bin", &[7u8; 100][..])
                .unwrap();
            builder.finish().unwrap();
        }
        let refused = read_entry_bounded(&tar_path, "big.bin", 10)
            .expect_err("a 100-byte tar entry does not fit a 10-byte limit");
        assert!(refused.contains("larger"), "{refused}");
        std::fs::remove_file(&tar_path).ok();
    }

    #[test]
    fn an_archived_text_preview_is_refused_from_its_listed_size() {
        let zip_path = temp("preview-helper.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            writer
                .start_file("notes.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hello\n").unwrap();
            writer.finish().unwrap();
        }
        assert!(
            matches!(
                archived_preview_bytes(&zip_path, "notes.txt", PREVIEW_LIMIT + 1),
                Some(Preview::TooLarge)
            ),
            "past the preview limit the listed size alone refuses the entry"
        );
        assert!(
            matches!(
                archived_preview_bytes(&zip_path, "notes.txt", 6),
                Some(Preview::Text(text)) if text == "hello\n"
            ),
            "within the limit the entry previews as its bytes"
        );
        assert!(
            archived_preview_bytes(&zip_path, "gone.txt", 6).is_none(),
            "an entry that is no longer there previews nothing"
        );
        std::fs::remove_file(&zip_path).ok();
    }
}
