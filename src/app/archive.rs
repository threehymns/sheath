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
use std::io::Read;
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
    pub(super) fn search(&self, query: &str, limit: usize) -> super::scan::Found {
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
    /// archive was read (no `..` parts), so nothing written escapes `to`.
    pub(super) fn write_entry(&self, inner: &str, to: &Path) -> Result<(), String> {
        let item = self
            .items
            .iter()
            .find(|item| item.inner == inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        if !item.is_dir {
            let bytes = self.read(inner)?;
            fs::write(to, bytes)
                .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
            return apply_metadata(to, item.mode, item.modified);
        }
        fs::create_dir_all(to)
            .map_err(|err| format!("Couldn’t create “{}”: {err}", to.display()))?;
        let prefix = format!("{inner}/");
        for sub in &self.items {
            let Some(rel) = sub.inner.strip_prefix(&prefix) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let target = to.join(rel);
            if sub.is_dir {
                fs::create_dir_all(&target)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", target.display()))?;
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
                }
                let bytes = self.read(&sub.inner)?;
                fs::write(&target, bytes)
                    .map_err(|err| format!("Couldn’t write “{}”: {err}", target.display()))?;
                apply_metadata(&target, sub.mode, sub.modified)?;
            }
        }
        Ok(())
    }

    /// One entry's bytes, decompressing just that entry.
    pub(super) fn read(&self, inner: &str) -> Result<Vec<u8>, String> {
        let source = self
            .source_of(inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        read_entry_bounded(&self.file, &source, u64::MAX)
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
        let location = Location::Archive {
            file,
            inner: String::new(),
        };
        if self.location() == location {
            self.reload();
            return;
        }
        self.push(location.clone());
        self.show(location, None);
    }

    /// Shows a folder inside an archive.
    pub(super) fn navigate_archive(&mut self, file: PathBuf, inner: String) {
        let location = Location::Archive { file, inner };
        if self.location() == location {
            self.reload();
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
        let bytes = archive.read(inner)?;
        let mut target = extracted_dir(&file);
        for part in inner.split('/').filter(|part| !part.is_empty()) {
            target.push(part);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&target, &bytes).map_err(|err| err.to_string())?;
        super::paths::open_external(&target)
    }

    /// A folder's size inside the archive, read from the entries already in memory.
    pub(super) fn archive_size(&mut self, inner: &str) -> Option<(u64, usize)> {
        self.archive.as_ref().map(|archive| archive.total(inner))
    }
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
        let file = fs::OpenOptions::new()
            .write(true)
            .open(to)
            .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
        file.set_times(fs::FileTimes::new().set_modified(modified))
            .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))?;
    }
    let mode = mode
        .map(|mode| mode & 0o777)
        .filter(|mode| *mode != 0)
        .unwrap_or(0o644);
    fs::set_permissions(to, fs::Permissions::from_mode(mode))
        .map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()))
}

#[cfg(not(unix))]
fn apply_metadata(
    _to: &Path,
    _mode: Option<u32>,
    _modified: Option<SystemTime>,
) -> Result<(), String> {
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
        let entry = archive.by_index(index).map_err(|err| err.to_string())?;
        let name = entry.name().map_err(|err| err.to_string())?.into_owned();
        let modified = entry.last_modified().and_then(zip_time);
        let mode = entry.unix_mode();
        add(
            &mut items,
            &name,
            &name,
            entry.is_dir(),
            entry.size(),
            modified,
            mode,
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
        add(&mut items, &name, &name, is_dir, size, modified, mode)?;
    }
    Ok(items.into_values().collect())
}

/// Files an entry under its normalized name, adding the folders its path passes through. Two
/// entries the archive itself lists under one normalized path are a duplicate and fail the
/// open — silently keeping the first would hide one of them. A folder synthesized from a
/// deeper entry's name is not a listing, so the archive's own directory entry for it simply
/// takes its place.
fn add(
    items: &mut BTreeMap<String, Item>,
    name: &str,
    source: &str,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    mode: Option<u32>,
) -> Result<(), String> {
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
                source.to_owned()
            },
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
    use std::io::Write as _;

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
