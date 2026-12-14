use super::extract::{apply_metadata, create_out};
use super::{Format, Item, kind, normalize};
use crate::app::entry::preview_bytes;
use crate::app::{PREVIEW_LIMIT, Preview};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Reads `file`'s entries from `handle`, the handle the caller took the file's
/// stamp from: the entries and the stamp therefore always describe one and the
/// same file, even if another process replaces the path while this runs.
pub(super) fn read_items(file: &Path, handle: File) -> Result<Vec<Item>, String> {
    match kind(file).ok_or_else(|| "that file is not an archive".to_owned())? {
        Format::Zip => zip_items(handle),
        Format::Tar(gz) => tar_items(handle, gz),
    }
}

fn zip_items(handle: File) -> Result<Vec<Item>, String> {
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
        // Only regular files, folders and symlinks (recreated as links) extract as
        // themselves; a special file the unix bits mark carries no payload to write.
        let unsupported = match mode.map(|mode| mode & 0o170000) {
            Some(0o100000 | 0o040000 | 0o120000) | None => false,
            Some(_) => true,
        };
        add(
            &mut items,
            &name,
            dir_named && symlink_target.is_none(),
            unsupported,
            size,
            modified,
            mode,
            Links {
                symlink: symlink_target,
                hardlink: None,
                zip_index: Some(index),
            },
        )?;
    }
    Ok(items.into_values().collect())
}

fn tar_items(handle: File, gz: bool) -> Result<Vec<Item>, String> {
    let reader = reader_from(handle, gz);
    let mut archive = tar::Archive::new(reader);
    let mut items = BTreeMap::new();
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        let name = path.to_string_lossy().into_owned();
        let header = entry.header();
        let entry_type = header.entry_type();
        let is_dir = entry_type.is_dir();
        // Only regular files and folders extract as themselves, and symlinks and
        // hardlinks as the links they are; special entries carry no payload to write.
        let unsupported = !matches!(
            entry_type,
            tar::EntryType::Regular
                | tar::EntryType::Continuous
                | tar::EntryType::GNUSparse
                | tar::EntryType::Directory
                | tar::EntryType::Symlink
                | tar::EntryType::Link
        );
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
            unsupported,
            size,
            modified,
            mode,
            Links {
                symlink: symlink_target,
                hardlink: hardlink_target,
                zip_index: None,
            },
        )?;
    }
    Ok(items.into_values().collect())
}

/// Where a link entry points, as its format stored it: a symlink's target verbatim, a
/// hardlink's target normalized inside the archive. A ZIP entry also carries its
/// position in the central directory, for a folder extraction's single open.
struct Links {
    symlink: Option<String>,
    hardlink: Option<String>,
    zip_index: Option<usize>,
}

/// Files an entry under its normalized name, adding the folders its path passes through. Two
/// entries the archive itself lists under one normalized path are a duplicate and fail the
/// open — silently keeping the first would hide one of them. A folder synthesized from a
/// deeper entry's name is not a listing, so the archive's own directory entry for it simply
/// takes its place.
#[allow(clippy::too_many_arguments)]
fn add(
    items: &mut BTreeMap<String, Item>,
    name: &str,
    is_dir: bool,
    unsupported: bool,
    size: u64,
    modified: Option<SystemTime>,
    mode: Option<u32>,
    links: Links,
) -> Result<(), String> {
    let Links {
        symlink: symlink_target,
        hardlink: hardlink_target,
        zip_index,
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
            explicit: false,
            unsupported: false,
            size: 0,
            modified,
            mode: None,
            source: String::new(),
            symlink_target: None,
            hardlink_target: None,
            zip_index: None,
        });
    }
    let entry = Item {
        inner: inner.clone(),
        name: leaf,
        is_dir,
        explicit: true,
        unsupported,
        size: if is_dir { 0 } else { size },
        modified,
        mode,
        source: if is_dir {
            String::new()
        } else {
            name.to_owned()
        },
        symlink_target,
        hardlink_target,
        zip_index,
    };
    match items.entry(inner.clone()) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(entry);
        }
        std::collections::btree_map::Entry::Occupied(mut slot) => {
            // A synthesized placeholder gives way to the explicit entry (its flags,
            // unsupported included); a second explicit entry under one normalized
            // path is a duplicate and fails the open instead of hiding one member.
            if slot.get().explicit {
                return Err(format!("duplicate entry “{inner}”"));
            }
            *slot.get_mut() = entry;
        }
    }
    Ok(())
}

fn open_reader(file: &Path, gz: bool) -> Result<Box<dyn Read>, String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    Ok(reader_from(handle, gz))
}

fn reader_from(handle: File, gz: bool) -> Box<dyn Read> {
    if gz {
        Box::new(flate2::read::GzDecoder::new(handle))
    } else {
        Box::new(handle)
    }
}

/// One entry's bytes by the name the archive stored it under, read up to `limit` bytes: the
/// header's own size refuses an oversized entry before its data is touched, and the read stops
/// one byte past the limit so an entry that lies about its size still cannot fill memory. For
/// a tar this still scans from the archive's start to reach the entry — on the preview worker
/// that is time off the frame thread, which is where previews fetch.
pub(crate) fn read_entry_bounded(file: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    match kind(file) {
        Some(Format::Zip) => read_zip_bounded(file, name, limit),
        Some(Format::Tar(gz)) => read_tar_bounded(file, gz, name, limit),
        None => Err("That file is not an archive.".into()),
    }
}

/// The text preview of one archived entry, read on a worker. Its listed size refuses an
/// oversized entry as a file on disk is refused from its metadata, and the bounded read
/// stops at the same limit, so an entry that grew past it previews nothing.
pub(crate) fn archived_preview_bytes(file: &Path, source: &str, size: u64) -> Option<Preview> {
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
    // The declared size is untrusted: cap the preallocation (a crafted header can
    // claim exabytes) and let the read grow only as bytes actually arrive.
    let mut bytes = Vec::with_capacity(entry.size().min(8 * 1024 * 1024) as usize);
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
        let display = normalize(&path.to_string_lossy());
        if display != normalize(name) {
            continue;
        }
        let declared = entry.header().size().unwrap_or(0);
        if declared > limit {
            return Err(too_large(limit));
        }
        // The declared size is untrusted: cap the preallocation (a crafted header can
        // claim exabytes) and let the read grow only as bytes actually arrive.
        let mut bytes = Vec::with_capacity(declared.min(8 * 1024 * 1024) as usize);
        (&mut entry)
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        if bytes.len() as u64 > limit {
            return Err(too_large(limit));
        }
        if entry.header().entry_type() != tar::EntryType::GNUSparse
            && bytes.len() as u64 != declared
        {
            return Err(format!("“{display}” is truncated in the archive."));
        }
        return Ok(bytes);
    }
    Err(format!("“{name}” is no longer in the archive."))
}

/// Streams a tar once, writing each wanted regular member (by normalized name) as it
/// passes: a duplicate normalized name keeps the first member, as the listing did.
/// Each member is claimed exclusively, streamed in bounded chunks, and stamped with
/// the mode and time the archive carried it — restarting the reader per member would
/// re-decompress everything before it, and reading a member whole would hold the
/// largest entry in memory to write it out again.
pub(super) fn stream_tar_matches(
    file: &Path,
    gz: bool,
    targets: &BTreeMap<String, (PathBuf, Option<u32>, Option<SystemTime>)>,
) -> Result<(), String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| err.to_string())?;
    let mut done: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        let name = normalize(&path.to_string_lossy());
        let Some((target, mode, modified)) = targets.get(&name) else {
            continue;
        };
        if done.contains(&name) {
            continue;
        }
        let declared = entry.header().size().unwrap_or(0);
        let declared = if entry.header().entry_type() == tar::EntryType::GNUSparse {
            None
        } else {
            Some(declared)
        };
        let mut out = create_out(target, true)?;
        copy_entry_chunks(&mut entry, &mut out, declared, target)?;
        drop(out);
        apply_metadata(target, *mode, *modified)?;
        done.insert(name);
    }
    if let Some(missing) = targets.keys().find(|name| !done.contains(*name)) {
        return Err(format!("“{missing}” is no longer in the archive."));
    }
    Ok(())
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

/// Streams the wanted ZIP members out of one opened archive, each sought by the
/// position the reader enumerated it at: parsing the central directory once
/// serves every member, where restarting the reader per member would re-parse
/// it (and reopen the file) for each one. The entry at each position must still
/// carry the name it was listed under — the archive may have changed since —
/// otherwise it is reported as no longer in the archive, as a single-entry
/// extraction reports it. Each member is claimed exclusively,
/// streamed in bounded chunks, and stamped with the mode and time the archive
/// carried it, as a single-entry extraction stamps it.
pub(super) fn stream_zip_matches(
    file: &Path,
    targets: &[(usize, String, PathBuf, Option<u32>, Option<SystemTime>)],
) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    for (index, source, target, mode, modified) in targets {
        let mut entry = archive.by_index(*index).map_err(|err| err.to_string())?;
        if entry.name().map_err(|err| err.to_string())? != source.as_str() {
            return Err(format!("“{source}” is no longer in the archive."));
        }
        let declared = entry.size();
        let mut out = create_out(target, true)?;
        copy_entry_chunks(&mut entry, &mut out, Some(declared), target)?;
        drop(out);
        apply_metadata(target, *mode, *modified)?;
    }
    Ok(())
}

pub(super) fn stream_zip_entry(
    file: &Path,
    name: &str,
    to: &Path,
    exclusive: bool,
) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    let declared = entry.size();
    let mut out = create_out(to, exclusive)?;
    copy_entry_chunks(&mut entry, &mut out, Some(declared), to)
}

pub(super) fn stream_tar_entry(
    file: &Path,
    gz: bool,
    name: &str,
    to: &Path,
    exclusive: bool,
) -> Result<(), String> {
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
        let mut out = create_out(to, exclusive)?;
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
