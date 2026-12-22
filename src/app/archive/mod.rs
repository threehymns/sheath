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

mod app;
mod extract;
mod read;
#[cfg(test)]
mod tests;

pub(super) use read::{archived_preview_bytes, read_entry_bounded};

use super::Entry;
use read::read_items;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// One ZIP member queued for streaming extraction: its central-directory index, the name it
/// was listed under, where it lands, and the mode and modification time to stamp on it.
type ZipTarget = (usize, String, PathBuf, Option<u32>, Option<SystemTime>);

pub(super) struct Archive {
    pub(super) file: PathBuf,
    /// The folder inside the archive on screen, empty at its root.
    pub(super) inner: String,
    items: Vec<Item>,
    // Per-folder counts derived from `items`, rebuilt whenever they are: how many
    // immediate children a folder holds, and the bytes and item count below it.
    stats: HashMap<String, DirStat>,
    /// Identity of the file `items` were read from, taken from the very handle that
    /// supplied the entries (see [`Stamp`]). A re-read while it still matches answers
    /// from `items` instead of parsing again ([`refresh_unless_fresh`](Self::refresh_unless_fresh));
    /// one whose stamp moved (or cannot be taken: the file is gone) re-reads, so a
    /// deletion still errors. A watcher change or an explicit Refresh clears the
    /// stamp ([`invalidate`](Self::invalidate)), so those re-read even when a
    /// replacement preserved every stamp field.
    stamp: Option<Stamp>,
}

/// What could tell a replacement archive apart from the file `items` came from:
/// size+mtime everywhere, and — where offered — device, inode and change time,
/// which a rename-replacement or an mtime-preserving rewrite cannot preserve.
/// Where only size+mtime exist, an equal-stamp replacement can slip past an
/// ordinary navigation; watcher and Refresh invalidate instead of trusting.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    changed: (i64, i64),
}

#[derive(Default)]
struct DirStat {
    // The positions in `items` of this folder's immediate children, in `items` order:
    // `listing` walks these instead of scanning every entry below the folder to
    // filter out the deeper ones, so listing a folder costs its own row count,
    // not the archive's subtree size.
    child_indices: Vec<usize>,
    bytes: u64,
    items: usize,
}

/// The stat for `key`, inserting it on first use. The borrowed lookup runs first, so a key
/// already present costs no owned `String` on this rebuild's hot path.
fn stat_for<'a>(stats: &'a mut HashMap<String, DirStat>, key: &str) -> &'a mut DirStat {
    if !stats.contains_key(key) {
        stats.insert(key.to_owned(), DirStat::default());
    }
    stats
        .get_mut(key)
        .expect("just inserted or already present")
}

/// The per-folder counts for `items`, keyed by the folder's inner path (the root is "").
/// Ancestors are visited in place from `item.inner`'s own slices, so rebuilding on every
/// open/refresh allocates a key only for a folder seen for the first time.
fn dir_stats(items: &[Item]) -> HashMap<String, DirStat> {
    let mut stats: HashMap<String, DirStat> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let parent = match item.inner.rsplit_once('/') {
            Some((parent, _)) => parent,
            None => "",
        };
        stat_for(&mut stats, parent).child_indices.push(index);
        for ancestor in std::iter::once("").chain(
            item.inner
                .bytes()
                .enumerate()
                .filter_map(|(index, byte)| (byte == b'/').then_some(&item.inner[..index])),
        ) {
            let stat = stat_for(&mut stats, ancestor);
            stat.items += 1;
            if !item.is_dir {
                stat.bytes += item.size;
            }
        }
    }
    stats
}

/// `items` comes out of a BTreeMap keyed by inner path, so it is sorted by `inner`:
/// the binary searches and prefix ranges below rely on it.
fn debug_assert_sorted(items: &[Item]) {
    debug_assert!(
        items.windows(2).all(|pair| pair[0].inner < pair[1].inner),
        "archive items are sorted by inner"
    );
}

struct Item {
    // The entry's path inside the archive, with `/` separators and no `./` or `..` parts.
    inner: String,
    name: String,
    is_dir: bool,
    // Whether the archive itself carries this entry, as opposed to a folder synthesized
    // from a deeper member's path: an explicit entry replaces its placeholder (so an
    // unsupported link keeps its flag), and only a listed path can be a duplicate —
    // a second explicit entry under one normalized path fails the open.
    explicit: bool,
    // A special file (neither regular file nor folder nor a link this extraction
    // recreates): reading it yields no payload of its own, so extraction refuses it
    // instead of writing an empty file.
    unsupported: bool,
    size: u64,
    modified: Option<SystemTime>,
    // The unix permission bits the archive carries, when it carries any: applied to an
    // extracted file so an executable stays executable.
    mode: Option<u32>,
    // The name the archive itself uses, which a read looks the entry up by. A synthesized
    // folder has none.
    source: String,
    // Where a symlink entry points, exactly as stored. Such an entry is extracted as a link,
    // after every regular file, so no later entry can write through it.
    symlink_target: Option<String>,
    // Where a hardlink entry points inside the archive (normalized), materialized on
    // extraction as a copy of the already-extracted target when there is one.
    hardlink_target: Option<String>,
    // The entry's position in a ZIP's central directory, where the reader enumerated
    // it: a folder extraction seeks each member by that position instead of reopening
    // the archive (and re-parsing the whole directory) per member. None for a tar
    // entry or a synthesized folder.
    zip_index: Option<usize>,
}

/// The stamp of the file behind `handle`: [`Stamp`] from that handle's own
/// metadata, never from a separate stat of the path, so a parse and its stamp
/// cannot describe two different files when the path is replaced between them.
/// Taken with `std::fs` rather than the vfs: this module is desktop-only, and
/// the stamp only ever compares against another stamp taken the same way.
#[cfg(unix)]
fn stamp_of(handle: &File) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let metadata = handle.metadata().ok()?;
    Some(Stamp {
        size: metadata.len(),
        modified: metadata.modified().ok(),
        device: metadata.dev(),
        inode: metadata.ino(),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
}

#[cfg(not(unix))]
fn stamp_of(handle: &File) -> Option<Stamp> {
    let metadata = handle.metadata().ok()?;
    Some(Stamp {
        size: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

/// The stamp of the file `file` names now, from a fresh handle: the O(1)
/// check the fresh fast path rests on.
fn file_stamp(file: &Path) -> Option<Stamp> {
    stamp_of(&File::open(file).ok()?)
}

impl Archive {
    pub(super) fn open(file: PathBuf, inner: String) -> Result<Archive, String> {
        // One handle supplies both the stamp and the entries, so the two cannot
        // describe different files when the path is replaced between them.
        let handle = File::open(&file).map_err(|err| err.to_string())?;
        let stamp = stamp_of(&handle);
        let items = read_items(&file, handle)?;
        debug_assert_sorted(&items);
        let stats = dir_stats(&items);
        let inner = normalize(&inner);
        Ok(Archive {
            file,
            inner,
            items,
            stats,
            stamp,
        })
    }

    /// Points this archive at `inner` when it is the archive `file` names — the reuse
    /// `show_archive_location` and `show` make of the archive already in memory for a
    /// step between two of its folders, instead of parsing the same file again for
    /// the folder change alone. The folder is normalized the way `open` normalized
    /// it; whether it still exists is settled by the read that follows, exactly as
    /// a fresh open's first read settled it. Returns whether the archive was retargeted.
    pub(super) fn retarget(&mut self, file: &Path, inner: &str) -> bool {
        if self.file != file {
            return false;
        }
        self.inner = normalize(inner);
        true
    }

    /// Reads the archive again, keeping the folder on screen when it is still there. This is what
    /// Refresh does, so an archive that changed under the window shows its new entries.
    pub(super) fn refresh(&mut self) -> Result<(), String> {
        // One handle supplies both the stamp and the entries, as in `open`.
        let handle = File::open(&self.file).map_err(|err| err.to_string())?;
        let stamp = stamp_of(&handle);
        let items = read_items(&self.file, handle)?;
        debug_assert_sorted(&items);
        self.stats = dir_stats(&items);
        self.items = items;
        self.stamp = stamp;
        self.drop_missing_inner();
        Ok(())
    }

    /// The read `show` runs for a showing, answered from the items already in memory
    /// while the archive file is unchanged since they were read — parsing the same
    /// file again (a ZIP's central directory, a tar.gz inflated whole) for an inner
    /// step, a reload or a watcher wake could only show the same entries. The folder
    /// on screen is still dropped when those items no longer hold it, exactly as a
    /// re-read drops it. A changed stamp (or a vanished file) re-reads, so a Refresh
    /// or watcher change to a changed archive surfaces here as it always did.
    pub(super) fn refresh_unless_fresh(&mut self) -> Result<(), String> {
        if self.is_fresh() {
            self.drop_missing_inner();
            return Ok(());
        }
        self.refresh()
    }

    /// Whether `items` still describe the file on disk: a stamp was taken from
    /// them and has not moved since. A cleared stamp is never fresh.
    fn is_fresh(&self) -> bool {
        self.stamp.is_some() && self.stamp == file_stamp(&self.file)
    }

    /// Drops the stamp's trust in `items`, so the next read re-parses: a
    /// watcher-observed change and an explicit Refresh invalidate, covering a
    /// replacement that preserved size+mtime. A failed re-read leaves it
    /// cleared, so the next read retries the parse rather than trusting again.
    pub(super) fn invalidate(&mut self) {
        self.stamp = None;
    }

    /// Makes the parked archive safe to navigate with: fresh items stand, a
    /// moved/cleared stamp re-reads first, and a failed re-read errors with
    /// `items` and the folder on screen untouched, so the caller can refuse
    /// the step before committing it. One stamp check fresh, one parse not.
    pub(super) fn ensure_fresh(&mut self) -> Result<(), String> {
        if self.is_fresh() {
            return Ok(());
        }
        self.refresh()
    }

    /// Drops the folder on screen back to the archive's root when the items in memory
    /// no longer hold it.
    fn drop_missing_inner(&mut self) {
        if !self.inner.is_empty() && self.item(&self.inner).is_none() {
            self.inner.clear();
        }
    }

    /// The item at `inner`, by binary search over the sorted items.
    fn item(&self, inner: &str) -> Option<&Item> {
        self.items
            .binary_search_by(|item| item.inner.as_str().cmp(inner))
            .ok()
            .map(|index| &self.items[index])
    }

    /// The item at `inner` when it is a file there, as the lookups that read an entry's
    /// bytes or size have always required.
    fn file_item(&self, inner: &str) -> Option<&Item> {
        self.item(inner).filter(|item| !item.is_dir)
    }

    /// The items under `prefix`: one contiguous range of the sorted items, found by two
    /// binary searches instead of a scan of every entry.
    fn prefix_range(&self, prefix: &str) -> &[Item] {
        let lo = self
            .items
            .partition_point(|item| item.inner.as_str() < prefix);
        let hi = self
            .items
            .partition_point(|item| item.inner.as_str() < prefix || item.inner.starts_with(prefix));
        &self.items[lo..hi]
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

    /// The rows for the folder on screen: its immediate children, folders and files alike,
    /// taken from the child positions `dir_stats` recorded — a folder with two rows in a
    /// 100k-entry archive lists two rows' worth of work, not a scan of its whole subtree.
    /// A folder the items hold nothing under (or that is gone) lists nothing, as the
    /// prefix scan this replaces did.
    pub(super) fn listing(&self) -> Vec<Entry> {
        let Some(stat) = self.stats.get(&self.inner) else {
            return Vec::new();
        };
        stat.child_indices
            .iter()
            .map(|&index| {
                let item = &self.items[index];
                Entry::archived(
                    self.file.join(&item.inner),
                    item.name.clone(),
                    item.is_dir,
                    item.size,
                    item.modified,
                    None,
                )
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
        for item in self.prefix_range(&prefix) {
            let Some(rest) = item.inner.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() || !super::scan::contains_folded(&item.name, query) {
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
        self.stats
            .get(inner)
            .map_or(0, |stat| stat.child_indices.len())
    }

    /// The entry's uncompressed size, or None when the name is not a file in here.
    #[cfg(test)]
    fn size_of(&self, inner: &str) -> Option<u64> {
        self.file_item(inner).map(|item| item.size)
    }

    /// The name the archive itself stored the entry under, for a read by name on a worker.
    /// Looking it up here touches only the entries already in memory; the bytes are fetched
    /// where the lookup's answer is used, off the frame thread.
    pub(super) fn source_of(&self, inner: &str) -> Option<String> {
        self.file_item(inner).map(|item| item.source.clone())
    }

    /// Every file below `inner`, as a folder's size reads: their bytes, and how many items
    /// (folders and files) it took to hold them.
    pub(super) fn total(&self, inner: &str) -> (u64, usize) {
        self.stats
            .get(inner)
            .map_or((0, 0), |stat| (stat.bytes, stat.items))
    }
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
