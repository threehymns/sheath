use super::read::{stream_tar_entry, stream_tar_matches, stream_zip_entry, stream_zip_matches};
use super::{Archive, Format, Item, kind};
use crate::vfs as fs;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

impl Archive {
    /// Writes the entry at `inner` out to `to`: the file itself, or for a folder the folder
    /// and everything below it, relative paths kept. Entry names were normalized when the
    /// archive was read (no `..` parts), so nothing written escapes `to` — and a relative
    /// path carrying a drive prefix or root is refused outright, since joining one would
    /// leave `to` behind entirely on Windows. Regular content lands first (streamed in
    /// one pass, tar or ZIP alike), then hardlinks materialize from what
    /// landed, then symlinks are created last, so nothing writes through a link this
    /// extraction made. A write that fails halfway removes the tree it made for this
    /// entry; links that could not be made are reported as one skipped count in the
    /// error, with the rest left in place.
    pub(crate) fn write_entry(&self, inner: &str, to: &Path) -> Result<(), String> {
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
            .item(inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        if archive_path_unsafe(inner) {
            return Err(format!(
                "“{inner}” names a place outside the extraction folder."
            ));
        }
        // Before dispatch: a special entry can carry directory shape, which must not
        // turn the folder branch into a silent extraction. Symlinks and hardlinks are
        // not special in this sense — they extract as the links they are, below.
        if item.unsupported {
            return Err(format!(
                "“{inner}” is a special file inside the archive, which Sheath can’t extract yet."
            ));
        }
        if item.symlink_target.is_some() || item.hardlink_target.is_some() || !item.is_dir {
            if fs::lexists(to) {
                return Err(already_exists(to));
            }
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
            self.stream_entry_to_file_exclusive(inner, to)?;
            apply_metadata(to, item.mode, item.modified)?;
            return Ok(0);
        }
        // The folder's members first, every relative path checked before anything is
        // written: one unsafe or conflicting member refuses the folder whole.
        let prefix = format!("{inner}/");
        let subs: Vec<(&Item, String)> = self
            .prefix_range(&prefix)
            .iter()
            .filter_map(|sub| {
                let rel = sub.inner.strip_prefix(&prefix)?;
                (!rel.is_empty()).then(|| (sub, rel.to_owned()))
            })
            .collect();
        for (sub, rel) in &subs {
            if archive_path_unsafe(rel) {
                return Err(format!(
                    "“{rel}” names a place outside the extraction folder."
                ));
            }
            if sub.unsupported {
                return Err(format!(
                    "“{rel}” is a special file inside the archive, which Sheath can’t extract yet."
                ));
            }
        }
        // The destination is claimed exclusively first: a name another process took
        // after `paste_name` chose it is a collision, never a tree to adopt and roll back.
        if fs::lexists(to) {
            return Err(already_exists(to));
        }
        fs::create_dir(to).map_err(|err| {
            if err.kind() == std::io::ErrorKind::AlreadyExists {
                already_exists(to)
            } else {
                format!("Couldn’t create “{}”: {err}", to.display())
            }
        })?;
        let mut folders: Vec<(PathBuf, Option<u32>, Option<SystemTime>)> =
            vec![(to.to_path_buf(), item.mode, item.modified)];
        let mut hardlinks: Vec<&Item> = Vec::new();
        let mut symlinks: Vec<&Item> = Vec::new();
        let mut regulars: Vec<(&Item, String)> = Vec::new();
        for (sub, rel) in &subs {
            if sub.symlink_target.is_some() {
                symlinks.push(sub);
            } else if sub.hardlink_target.is_some() {
                hardlinks.push(sub);
            } else if sub.is_dir {
                let target = to.join(rel);
                fs::create_dir_all(&target)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", target.display()))?;
                folders.push((target, sub.mode, sub.modified));
            } else {
                regulars.push((sub, rel.clone()));
            }
        }
        // Regular content lands first, streamed in bounded chunks and claimed
        // exclusively. Each archive is read once for all of them: restarting a tar
        // reader per member would re-decompress everything before it, and restarting
        // a ZIP reader would re-parse its central directory per member.
        match kind(&self.file) {
            Some(Format::Tar(gz)) => {
                let mut targets: BTreeMap<String, (PathBuf, Option<u32>, Option<SystemTime>)> =
                    BTreeMap::new();
                for (sub, rel) in &regulars {
                    targets.insert(sub.inner.clone(), (to.join(rel), sub.mode, sub.modified));
                }
                stream_tar_matches(&self.file, gz, &targets)?;
            }
            Some(Format::Zip) => {
                let mut targets: Vec<(usize, String, PathBuf, Option<u32>, Option<SystemTime>)> =
                    Vec::new();
                for (sub, rel) in &regulars {
                    let target = to.join(rel);
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|err| {
                            format!("Couldn’t create “{}”: {err}", parent.display())
                        })?;
                    }
                    let Some(index) = sub.zip_index else {
                        return Err(format!("“{}” is no longer in the archive.", sub.inner));
                    };
                    targets.push((index, sub.source.clone(), target, sub.mode, sub.modified));
                }
                if !targets.is_empty() {
                    stream_zip_matches(&self.file, &targets)?;
                }
            }
            None => return Err("That file is not an archive.".into()),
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
            if fs::lexists(&dest) {
                return Err(already_exists(&dest));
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
            if fs::lexists(&dest) {
                return Err(already_exists(&dest));
            }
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
    /// An existing file at `to` is replaced — this is the cache path `open_archived`
    /// writes, where the same entry is opened again and again.
    pub(super) fn stream_entry_to_file(&self, inner: &str, to: &Path) -> Result<(), String> {
        self.stream_entry_to_file_inner(inner, to, false)
    }

    /// [`stream_entry_to_file`](Self::stream_entry_to_file) as an extraction writes it:
    /// the destination is claimed exclusively, so a name taken since it was chosen is a
    /// collision to report, never a file to replace underneath its owner.
    fn stream_entry_to_file_exclusive(&self, inner: &str, to: &Path) -> Result<(), String> {
        self.stream_entry_to_file_inner(inner, to, true)
    }

    fn stream_entry_to_file_inner(
        &self,
        inner: &str,
        to: &Path,
        exclusive: bool,
    ) -> Result<(), String> {
        let source = self
            .source_of(inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        match kind(&self.file) {
            Some(Format::Zip) => stream_zip_entry(&self.file, &source, to, exclusive),
            Some(Format::Tar(gz)) => stream_tar_entry(&self.file, gz, &source, to, exclusive),
            None => Err("That file is not an archive.".into()),
        }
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
pub(super) fn remove_created(to: &Path) {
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
pub(super) fn apply_metadata(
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
pub(super) fn apply_metadata(
    to: &Path,
    _mode: Option<u32>,
    modified: Option<SystemTime>,
) -> Result<(), String> {
    if let Some(modified) = modified {
        stamp_modified(to, modified)?;
    }
    Ok(())
}

/// Whether an archive path could escape the folder it is joined to: a Windows prefix or
/// root component (the `C:` a member path can carry past the folder being extracted), or a
/// drive-shaped segment, which is a prefix waiting at the join on Windows.
fn archive_path_unsafe(path: &str) -> bool {
    use std::path::Component;
    Path::new(path)
        .components()
        .any(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
        || path.split('/').any(|part| {
            let bytes = part.as_bytes();
            bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
        })
}

/// The refusal for a destination an extraction was about to write over.
fn already_exists(target: &Path) -> String {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| target.display().to_string());
    format!("An item named “{name}” already exists there.")
}

/// Creates `target` exclusively (never truncating an existing file) at the umask's usual
/// mode: extraction writes no member modes of its own today.
fn create_new_file(target: &Path) -> std::io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666)
            .open(target)
    }
    #[cfg(not(unix))]
    {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
    }
}

/// The file an entry streams into: claimed exclusively where an extraction writes it,
/// created fresh where the cache path reopens the same entry.
pub(super) fn create_out(to: &Path, exclusive: bool) -> Result<File, String> {
    if !exclusive {
        return File::create(to).map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()));
    }
    match create_new_file(to) {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(already_exists(to)),
        Err(err) => Err(format!("Couldn’t write “{}”: {err}", to.display())),
    }
}
