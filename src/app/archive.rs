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
use super::preview::{ArchiveSource, ZipSeek};
use super::{App, Entry, Location, PREVIEW_LIMIT, Preview};
use crate::vfs as fs;
use rune::Image;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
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
    /// Whether `items` were just read by [`open`](Self::open) and no read has answered
    /// from them yet: the read `show` runs right after opening would only parse the same
    /// archive again, so that first read takes the items as they are. A re-read asked
    /// for on purpose (Refresh, a watcher change) clears it through `mark_stale` first,
    /// and every later read re-reads as it always did.
    fresh: bool,
}

#[derive(Default)]
struct DirStat {
    children: usize,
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
    for item in items {
        let parent = match item.inner.rsplit_once('/') {
            Some((parent, _)) => parent,
            None => "",
        };
        stat_for(&mut stats, parent).children += 1;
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
    // Where this ZIP entry's compressed bytes sit in the archive file, captured
    // from the same central-directory parse: a preview fetch seeks straight to
    // that span (the local header there still names the entry) instead of
    // re-parsing the whole directory per selection, the way the folder
    // extraction above already seeks by position. None for a tar entry or a
    // synthesized folder, and none once `mark_stale` drops the captures of a
    // parse the archive on disk has moved past.
    zip_seek: Option<ZipSeek>,
}

impl Archive {
    pub(super) fn open(file: PathBuf, inner: String) -> Result<Archive, String> {
        let items = read_items(&file)?;
        debug_assert_sorted(&items);
        let stats = dir_stats(&items);
        let inner = normalize(&inner);
        Ok(Archive {
            file,
            inner,
            items,
            stats,
            fresh: true,
        })
    }

    /// Whether this is the archive `location` names, its folder normalized the way
    /// `open` normalized it: the seat `show_archive_location` parks a just-opened
    /// archive in, for `show` to take instead of opening the file again.
    pub(super) fn is_showing(&self, file: &Path, inner: &str) -> bool {
        self.file == file && self.inner == normalize(inner)
    }

    /// Reads the archive again, keeping the folder on screen when it is still there. This is what
    /// Refresh does, so an archive that changed under the window shows its new entries.
    pub(super) fn refresh(&mut self) -> Result<(), String> {
        self.fresh = false;
        let items = read_items(&self.file)?;
        debug_assert_sorted(&items);
        self.stats = dir_stats(&items);
        self.items = items;
        self.drop_missing_inner();
        Ok(())
    }

    /// The next read parses the archive afresh, however recently it was opened: what an
    /// explicit Refresh and a watcher change to the archive file ask for.
    pub(super) fn mark_stale(&mut self) {
        self.fresh = false;
        // The captured ZIP spans describe the parse that produced these
        // items, and an archive rewritten since can leave a span pointing
        // at a local entry that still validates — an appended update keeps
        // the old header and payload at the captured offset while the
        // central directory names a newer entry elsewhere. Dropping the
        // spans here makes every preview requested until the next parse
        // (Refresh, a watcher reload) read by name, which sees the archive
        // as it stands. The clear runs once per stale marking, never per
        // preview, so an unchanged archive keeps its direct span reads.
        for item in &mut self.items {
            item.zip_seek = None;
        }
    }

    /// The read `show` runs after opening, answered from the items `open` just read —
    /// parsing the file again microseconds later could only show the same entries. The
    /// folder on screen is still dropped when those items no longer hold it, exactly as
    /// a re-read drops it. Every read after this one re-reads the archive as before.
    pub(super) fn refresh_unless_fresh(&mut self) -> Result<(), String> {
        if self.fresh {
            self.fresh = false;
            self.drop_missing_inner();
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

    /// The rows for the folder on screen: its immediate children, folders and files alike.
    pub(super) fn listing(&self) -> Vec<Entry> {
        let prefix = if self.inner.is_empty() {
            String::new()
        } else {
            format!("{}/", self.inner)
        };
        self.prefix_range(&prefix)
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
        self.stats.get(inner).map_or(0, |stat| stat.children)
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
                let mut targets: Vec<ZipTarget> = Vec::new();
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
    fn stream_entry_to_file(&self, inner: &str, to: &Path) -> Result<(), String> {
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
        if let Location::Archive { file, inner } = &location {
            match Archive::open(file.clone(), inner.clone()) {
                // Parked in `self.archive` for `show` to take: the archive is parsed
                // once for this navigation, not once to prove it opens and again to
                // show it.
                Ok(opened) => self.archive = Some(opened),
                Err(error) => {
                    self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
                    return;
                }
            }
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
    /// archive file, the entry's name as the archive itself stored it, its ZIP seek
    /// span when the archive is a ZIP, and the size the listing carries. Looking them
    /// up touches only the entries already in memory.
    pub(super) fn archived_text_source(
        &self,
        inner: &str,
    ) -> Option<(PathBuf, String, Option<ZipSeek>, u64)> {
        let archive = self.archive.as_ref()?;
        let item = archive.file_item(inner)?;
        Some((
            archive.file.clone(),
            item.source.clone(),
            item.zip_seek,
            item.size,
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
        let Some(item) = archive.file_item(inner) else {
            return Err(format!("“{inner}” is no longer in the archive."));
        };
        let file = archive.file.clone();
        let source = item.source.clone();
        let seek = item.zip_seek;
        let scale = self.image_scale();
        Ok(self.previews.request_archive(
            path,
            modified,
            size,
            scale,
            ArchiveSource { file, source, seek },
        ))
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
        // The entry's span in the file, from the directory parse already running:
        // previews seek to it rather than parsing this directory again per fetch.
        let seek = ZipSeek {
            header: entry.header_start(),
            compressed: entry.compressed_size(),
            size,
            crc32: entry.crc32(),
            method: entry.compression().to_u16(),
        };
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
                zip_seek: Some(seek),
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
                zip_seek: None,
            },
        )?;
    }
    Ok(items.into_values().collect())
}

/// Where a link entry points, as its format stored it: a symlink's target verbatim, a
/// hardlink's target normalized inside the archive. A ZIP entry also carries its
/// position in the central directory, for a folder extraction's single open, and
/// the span its bytes sit at, for a preview's direct seek.
struct Links {
    symlink: Option<String>,
    hardlink: Option<String>,
    zip_index: Option<usize>,
    zip_seek: Option<ZipSeek>,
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
        zip_seek,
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
            zip_seek: None,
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
        zip_seek,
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
/// one byte past the limit so an entry that lies about its size still cannot fill memory. A ZIP
/// entry carrying `seek` (captured when the archive opened) is read straight from its span;
/// without one the central directory is parsed to find it by name, as before. A tar still scans
/// from the archive's start to reach the entry — a tar.gz must inflate everything before it,
/// format-inherent, so only the per-entry name work is saved — on the preview worker, which is
/// where previews fetch.
pub(super) fn read_entry_bounded(
    file: &Path,
    name: &str,
    seek: Option<ZipSeek>,
    limit: u64,
) -> Result<Vec<u8>, String> {
    match kind(file) {
        Some(Format::Zip) => read_zip_bounded(file, name, seek, limit),
        Some(Format::Tar(gz)) => read_tar_bounded(file, gz, name, limit),
        None => Err("That file is not an archive.".into()),
    }
}

/// The text preview of one archived entry, read on a worker. Its listed size refuses an
/// oversized entry as a file on disk is refused from its metadata, and the bounded read
/// stops at the same limit, so an entry that grew past it previews nothing.
pub(super) fn archived_preview_bytes(
    file: &Path,
    source: &str,
    seek: Option<ZipSeek>,
    size: u64,
) -> Option<Preview> {
    if size > PREVIEW_LIMIT {
        return Some(Preview::TooLarge);
    }
    let bytes = read_entry_bounded(file, source, seek, PREVIEW_LIMIT).ok()?;
    Some(preview_bytes(&bytes))
}

fn too_large(limit: u64) -> String {
    format!(
        "That entry is larger than {} and will not be read whole.",
        crate::format::size(limit)
    )
}

fn read_zip_bounded(
    file: &Path,
    name: &str,
    seek: Option<ZipSeek>,
    limit: u64,
) -> Result<Vec<u8>, String> {
    // A span answer is taken only when it validates whole. `None` (the
    // header there is not this entry's) and a validation error alike fall
    // through to the by-name read below, under the same limit: the archive
    // may have been rewritten since it opened at the same name and offset,
    // leaving the captured sizes or CRC describing bytes that are no
    // longer there, and the by-name read reports the entry as it stands.
    if let Some(seek) = seek
        && let Some(Ok(bytes)) = read_zip_at(file, name, seek, limit)
    {
        return Ok(bytes);
    }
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

/// Reads the ZIP entry at `seek`'s span directly: seeks to its local header, checks the
/// header still names this entry (the archive may have changed since it opened, or the
/// stored name may not round-trip through the reader's decoding), then inflates the
/// compressed span the central directory declared, bounded like the by-name read and
/// checked against its declared size and CRC, as that read checks them. The decoder
/// is the central directory's method (`seek.method`), as a by-name read's is: the
/// captured sizes and CRC describe decoding that way, and the local header's method
/// need not agree with it. `None` hands the fetch back to the by-name read: a header
/// that is not this entry's, an encrypted entry, or a compression this direct span
/// does not inflate (stored and deflate are the spans read here; anything else the
/// by-name read refuses or handles as before). A validation mismatch is reported
/// as `Some(Err(..))` for the caller to retry by name.
fn read_zip_at(
    file: &Path,
    name: &str,
    seek: ZipSeek,
    limit: u64,
) -> Option<Result<Vec<u8>, String>> {
    if seek.size > limit {
        return Some(Err(too_large(limit)));
    }
    let mut handle = File::open(file).ok()?;
    handle.seek(SeekFrom::Start(seek.header)).ok()?;
    let mut header = [0u8; 30];
    handle.read_exact(&mut header).ok()?;
    // Local file header: signature, flags, method, then the name and extra lengths
    // that say where its data starts. Anything unexpected gives up to the by-name
    // read, which reports the archive as it stands now.
    if header[..4] != [0x50, 0x4b, 0x03, 0x04] {
        return None;
    }
    let flags = u16::from_le_bytes([header[6], header[7]]);
    // The local header's method field (bytes 8..10) deliberately plays no
    // part here: the decoder is chosen by the central directory's method
    // captured in `seek`, matching the by-name read.
    if flags & 1 != 0 || !matches!(seek.method, 0 | 8) {
        return None;
    }
    let name_len = u16::from_le_bytes([header[26], header[27]]) as usize;
    let extra_len = u16::from_le_bytes([header[28], header[29]]) as u64;
    let mut stored = vec![0u8; name_len];
    handle.read_exact(&mut stored).ok()?;
    if stored.as_slice() != name.as_bytes() {
        return None;
    }
    handle.seek(SeekFrom::Current(extra_len as i64)).ok()?;
    let mut bytes = Vec::with_capacity(seek.size.min(8 * 1024 * 1024) as usize);
    let read = if seek.method == 0 {
        match handle
            .take(seek.compressed)
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
        {
            Ok(_) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    } else {
        match flate2::read::DeflateDecoder::new(handle.take(seek.compressed))
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
        {
            Ok(_) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    };
    match read {
        Err(error) => Some(Err(error)),
        Ok(()) if bytes.len() as u64 > limit => Some(Err(too_large(limit))),
        Ok(()) if bytes.len() as u64 != seek.size => {
            Some(Err(format!("“{name}” is truncated in the archive.")))
        }
        Ok(()) if crc32_ieee(&bytes) != seek.crc32 => Some(Err(format!(
            "“{name}” failed its CRC check in the archive."
        ))),
        Ok(()) => Some(Ok(bytes)),
    }
}

/// CRC-32 (IEEE) of `bytes`, the checksum a ZIP entry carries: table-driven, the
/// table built once at compile time.
fn crc32_ieee(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut index = 0;
        while index < 256 {
            let mut value = index as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 != 0 {
                    0xedb8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    let mut crc = !0u32;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

/// Whether a tar entry's stored path `raw` names the entry asked for: `source` is
/// that name as the archive stored it and `target` is its normalized form, hoisted
/// by the caller out of the scan. An exact stored-name match decides at once. A
/// clean stored path (no backslash, no empty, `.` or `..` part, no drive prefix)
/// is its own normalized form, so comparing it directly decides the match with no
/// allocation; a dirty one is normalized before comparing — never compared
/// directly with `target`, because `normalize` is not always a fixed point:
/// `normalize("C:C:foo.txt")` is `"C:foo.txt"`, but normalizing that gives
/// `"foo.txt"`, so an unclean path string-equal to `target` need not name the
/// target entry at all.
fn tar_entry_matches(raw: &str, source: &str, target: &str) -> bool {
    if raw == source {
        return true;
    }
    if is_clean_path(raw) {
        raw == target
    } else {
        normalize(raw) == target
    }
}

/// Whether `raw` is already in normalized form: normalizing it would hand it back
/// unchanged. Mirrors [`normalize`]'s rules without building the string.
fn is_clean_path(raw: &str) -> bool {
    !raw.contains('\\')
        && raw.split('/').enumerate().all(|(index, part)| {
            !(part.is_empty() || part == "." || part == "..")
                && !(index == 0
                    && part.len() >= 2
                    && part.as_bytes()[0].is_ascii_alphabetic()
                    && part.as_bytes()[1] == b':')
        })
}

fn read_tar_bounded(file: &Path, gz: bool, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| err.to_string())?;
    // Normalized once, before the scan: every skipped entry used to re-normalize
    // this constant (and allocate for itself) on its way past.
    let target = normalize(name);
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        if !tar_entry_matches(&path.to_string_lossy(), name, &target) {
            continue;
        }
        let display = &target;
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
fn create_out(to: &Path, exclusive: bool) -> Result<File, String> {
    if !exclusive {
        return File::create(to).map_err(|err| format!("Couldn’t write “{}”: {err}", to.display()));
    }
    match create_new_file(to) {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(already_exists(to)),
        Err(err) => Err(format!("Couldn’t write “{}”: {err}", to.display())),
    }
}

/// Streams a tar once, writing each wanted regular member (by normalized name) as it
/// passes: a duplicate normalized name keeps the first member, as the listing did.
/// Each member is claimed exclusively, streamed in bounded chunks, and stamped with
/// the mode and time the archive carried it — restarting the reader per member would
/// re-decompress everything before it, and reading a member whole would hold the
/// largest entry in memory to write it out again.
fn stream_tar_matches(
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
fn stream_zip_matches(file: &Path, targets: &[ZipTarget]) -> Result<(), String> {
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

fn stream_zip_entry(file: &Path, name: &str, to: &Path, exclusive: bool) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    let declared = entry.size();
    let mut out = create_out(to, exclusive)?;
    copy_entry_chunks(&mut entry, &mut out, Some(declared), to)
}

fn stream_tar_entry(
    file: &Path,
    gz: bool,
    name: &str,
    to: &Path,
    exclusive: bool,
) -> Result<(), String> {
    let reader = open_reader(file, gz)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| err.to_string())?;
    let target = normalize(name);
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?;
        if !tar_entry_matches(&path.to_string_lossy(), name, &target) {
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
        let refused = read_entry_bounded(&zip_path, "big.bin", None, 10)
            .expect_err("a 100-byte entry does not fit a 10-byte limit");
        assert!(refused.contains("larger"), "{refused}");
        assert_eq!(
            read_entry_bounded(&zip_path, "big.bin", None, 100)
                .unwrap()
                .len(),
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
        let refused = read_entry_bounded(&tar_path, "big.bin", None, 10)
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
                archived_preview_bytes(&zip_path, "notes.txt", None, PREVIEW_LIMIT + 1),
                Some(Preview::TooLarge)
            ),
            "past the preview limit the listed size alone refuses the entry"
        );
        assert!(
            matches!(
                archived_preview_bytes(&zip_path, "notes.txt", None, 6),
                Some(Preview::Text(text)) if text == "hello\n"
            ),
            "within the limit the entry previews as its bytes"
        );
        assert!(
            archived_preview_bytes(&zip_path, "gone.txt", None, 6).is_none(),
            "an entry that is no longer there previews nothing"
        );
        std::fs::remove_file(&zip_path).ok();
    }

    #[test]
    fn a_seeked_zip_read_matches_the_by_name_read() {
        let zip_path = temp("seeked.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("stored.bin", stored).unwrap();
            writer.write_all(b"stored bytes").unwrap();
            let deflated = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            writer.start_file("deflated.bin", deflated).unwrap();
            writer.write_all(b"deflated bytes, deflated bytes").unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(zip_path.clone(), String::new()).unwrap();
        let seek_of = |name: &str| {
            archive
                .item(name)
                .and_then(|item| item.zip_seek)
                .expect("a zip entry carries its span")
        };
        for name in ["stored.bin", "deflated.bin"] {
            let seek = seek_of(name);
            let by_name = read_entry_bounded(&zip_path, name, None, 1024).unwrap();
            assert_eq!(
                read_entry_bounded(&zip_path, name, Some(seek), 1024).unwrap(),
                by_name,
                "the seeked read of {name} is the by-name read"
            );
            let refused = read_entry_bounded(&zip_path, name, Some(seek), 1)
                .expect_err("past the limit the seeked read refuses the entry");
            assert!(refused.contains("larger"), "{refused}");
        }
        // Another entry's span names a different entry at its local header, so the
        // seeked read gives up to the by-name read rather than returning its bytes.
        let crossed =
            read_entry_bounded(&zip_path, "deflated.bin", Some(seek_of("stored.bin")), 1024)
                .unwrap();
        assert_eq!(crossed, b"deflated bytes, deflated bytes".to_vec());
        std::fs::remove_file(&zip_path).ok();
    }

    #[test]
    fn a_rewritten_zip_entry_is_read_by_name_when_its_span_goes_stale() {
        let zip_path = temp("rewritten-span.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("notes.txt", stored).unwrap();
            writer.write_all(b"old\n").unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(zip_path.clone(), String::new()).unwrap();
        let seek = archive
            .item("notes.txt")
            .and_then(|item| item.zip_seek)
            .expect("a zip entry carries its span");
        // Rewrite the archive in place: same entry name, same offset, same
        // length, new bytes (and so a new CRC in the new central directory).
        // The captured span's local header still names the entry, but its
        // declared CRC no longer validates the bytes now there.
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("notes.txt", stored).unwrap();
            writer.write_all(b"new\n").unwrap();
            writer.finish().unwrap();
        }
        assert_eq!(
            read_entry_bounded(&zip_path, "notes.txt", Some(seek), 1024).unwrap(),
            b"new\n".to_vec(),
            "a span that fails validation retries by name and serves the new entry"
        );
        std::fs::remove_file(&zip_path).ok();
    }

    #[test]
    fn a_zip_span_decodes_by_its_central_directory_method() {
        let zip_path = temp("cd-method.zip");
        let payload = b"deflated bytes, deflated bytes, deflated bytes, deflated bytes";
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let deflated = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            writer.start_file("data.bin", deflated).unwrap();
            writer.write_all(payload).unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(zip_path.clone(), String::new()).unwrap();
        let seek = archive
            .item("data.bin")
            .and_then(|item| item.zip_seek)
            .expect("a zip entry carries its span");
        // Patch only the local header's compression method to Stored (0):
        // the central directory still declares Deflated (8), its sizes and
        // CRC still describe the deflated span, and a by-name read decodes
        // by that central method.
        let mut bytes = std::fs::read(&zip_path).unwrap();
        let method_at = seek.header as usize + 8;
        assert_eq!(
            u16::from_le_bytes([bytes[method_at], bytes[method_at + 1]]),
            8,
            "the fixture's local method starts out deflated"
        );
        bytes[method_at] = 0;
        bytes[method_at + 1] = 0;
        std::fs::write(&zip_path, &bytes).unwrap();
        assert_eq!(
            read_zip_at(&zip_path, "data.bin", seek, 1024),
            Some(Ok(payload.to_vec())),
            "the span decoder follows the central-directory method, not the local header's"
        );
        assert_eq!(
            read_entry_bounded(&zip_path, "data.bin", Some(seek), 1024).unwrap(),
            payload.to_vec()
        );
        std::fs::remove_file(&zip_path).ok();
    }

    #[test]
    fn a_tar_match_does_not_accept_an_unclean_path_equal_to_the_target() {
        // normalize is not a fixed point here: "C:C:foo.txt" normalizes to
        // "C:foo.txt", which itself normalizes to "foo.txt". So the first
        // member's stored path equals the second member's normalized target
        // as a string, without naming that member.
        assert_eq!(normalize("C:C:foo.txt"), "C:foo.txt");
        assert_eq!(normalize("C:foo.txt"), "foo.txt");
        let tar_path = temp("unclean-target.tar");
        {
            let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
            for (name, payload) in [
                ("C:foo.txt", b"WRONG".as_slice()),
                ("C:C:foo.txt", b"RIGHT"),
            ] {
                let mut header = tar::Header::new_gnu();
                // Store the name as raw header bytes: `append_data` routes it
                // through path validation, which rejects a Windows drive
                // prefix before either assertion below can run.
                header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
                header.set_size(payload.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder.append(&header, payload).unwrap();
            }
            builder.finish().unwrap();
        }
        {
            // The fixture must store the exact dirty names, on every
            // platform, or the comparison below stops exercising the
            // unclean-path matcher.
            let mut archive = tar::Archive::new(File::open(&tar_path).unwrap());
            let stored: Vec<Vec<u8>> = archive
                .entries()
                .unwrap()
                .map(|entry| entry.unwrap().path_bytes().into_owned())
                .collect();
            assert_eq!(
                stored,
                vec![b"C:foo.txt".to_vec(), b"C:C:foo.txt".to_vec()],
                "the fixture stores the exact unclean names"
            );
        }
        assert_eq!(
            read_entry_bounded(&tar_path, "C:C:foo.txt", None, 1024).unwrap(),
            b"RIGHT".to_vec(),
            "the bounded read reaches the member actually stored under the source name"
        );
        let out_path = temp("unclean-target-out.txt");
        std::fs::remove_file(&out_path).ok();
        stream_tar_entry(&tar_path, false, "C:C:foo.txt", &out_path, false).unwrap();
        assert_eq!(
            std::fs::read(&out_path).unwrap(),
            b"RIGHT".to_vec(),
            "the streaming read shares the matcher and reaches the same member"
        );
        std::fs::remove_file(&tar_path).ok();
        std::fs::remove_file(&out_path).ok();
    }

    #[test]
    fn an_appended_zip_update_is_not_previewed_through_its_stale_span() {
        // An update that appends a new entry under the same name leaves the
        // old local header and payload where the captured span points, so
        // the span still validates against the old CRC: validation alone
        // cannot tell it is stale. `mark_stale` (a watcher change or
        // Refresh) is what knows the archive moved on, so it must drop the
        // captured spans and let the preview read by name.
        fn zip_with_payload(payload: &[u8]) -> Vec<u8> {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("notes.txt", stored).unwrap();
            writer.write_all(payload).unwrap();
            writer.finish().unwrap().into_inner()
        }
        fn central_layout(bytes: &[u8]) -> (usize, usize) {
            let eocd = bytes.len() - 22;
            assert_eq!(&bytes[eocd..eocd + 4], b"PK\x05\x06");
            let size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap());
            let offset = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap());
            (offset as usize, size as usize)
        }
        let old_zip = zip_with_payload(b"old\n");
        let new_zip = zip_with_payload(b"new\n");
        let (old_central, _) = central_layout(&old_zip);
        let (new_central, new_central_size) = central_layout(&new_zip);
        assert_eq!(&new_zip[new_central..new_central + 4], b"PK\x01\x02");
        // Splice: the old local entry, the new local entry appended behind
        // it, the new entry's central record repointed at the appended
        // header, and its end-of-central-directory record.
        let mut appended = old_zip[..old_central].to_vec();
        appended.extend_from_slice(&new_zip[..new_central]);
        let mut central = new_zip[new_central..new_central + new_central_size].to_vec();
        central[42..46].copy_from_slice(&(old_central as u32).to_le_bytes());
        appended.extend_from_slice(&central);
        let mut directory = new_zip[new_zip.len() - 22..].to_vec();
        directory[16..20].copy_from_slice(&((old_central + new_central) as u32).to_le_bytes());
        appended.extend_from_slice(&directory);

        let zip_path = temp("appended-span.zip");
        std::fs::write(&zip_path, &old_zip).unwrap();
        let mut archive = Archive::open(zip_path.clone(), String::new()).unwrap();
        let seek = archive
            .item("notes.txt")
            .and_then(|item| item.zip_seek)
            .expect("a zip entry carries its span");
        std::fs::write(&zip_path, &appended).unwrap();
        assert_eq!(
            read_entry_bounded(&zip_path, "notes.txt", Some(seek), 1024).unwrap(),
            b"old\n".to_vec(),
            "the captured span still validates against the pre-update payload"
        );
        assert_eq!(
            read_entry_bounded(&zip_path, "notes.txt", None, 1024).unwrap(),
            b"new\n".to_vec(),
            "a by-name read sees the appended entry"
        );
        archive.mark_stale();
        let item = archive
            .item("notes.txt")
            .expect("the entry is still listed");
        assert_eq!(item.zip_seek, None, "marking stale drops the captured span");
        assert_eq!(
            read_entry_bounded(&zip_path, "notes.txt", item.zip_seek, 1024).unwrap(),
            b"new\n".to_vec(),
            "after stale marking the preview reads the new entry, not the span"
        );
        let Some(Preview::Text(text)) =
            archived_preview_bytes(&zip_path, "notes.txt", item.zip_seek, item.size)
        else {
            panic!("the appended entry previews as the new text");
        };
        assert!(
            text.contains("new"),
            "the text preview shows the appended payload, got: {text:?}"
        );
        std::fs::remove_file(&zip_path).ok();
    }

    // Benchmarks for the archive index scans. Fixtures are built before any timing, and
    // nothing asserts here: run `--release` and compare the printed medians.
    //
    // cargo test --release perf_archive_children_20k \
    //   perf_archive_search_nomatch_100k perf_archive_lookup_tail_100k \
    //   perf_archive_preview_tail \
    //   -- --ignored --nocapture --test-threads=1

    fn bench_zip(name: &str, names: impl Iterator<Item = String>) -> PathBuf {
        let path = temp(name);
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for entry in names {
            writer.start_file(entry, options).unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
        path
    }

    fn bench_median(label: &str, calls: usize, samples: usize, mut each: impl FnMut() -> usize) {
        std::hint::black_box(each());
        let mut ms: Vec<f64> = Vec::with_capacity(samples);
        for _ in 0..samples {
            let at = std::time::Instant::now();
            let mut total = 0usize;
            for _ in 0..calls {
                total += each();
            }
            std::hint::black_box(total);
            ms.push(at.elapsed().as_secs_f64() * 1e3 / calls as f64);
        }
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "perf_archive {label:<28} median {:.4} ms/call (n={samples}, {calls} calls/sample)",
            ms[ms.len() / 2]
        );
    }

    #[test]
    #[ignore]
    fn perf_archive_children_20k() {
        // 200 folders of 100 files: the folder asked about holds 100 of the 20k entries.
        let path = bench_zip(
            "bench-children.zip",
            (0..200).flat_map(|folder| {
                (0..100).map(move |file| format!("d{folder:03}/f{file:03}.txt"))
            }),
        );
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        assert_eq!(archive.children("d000"), 100);
        bench_median("children(d000) of 20k", 50, 7, || archive.children("d000"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    #[ignore]
    fn perf_archive_search_nomatch_100k() {
        let path = bench_zip(
            "bench-search.zip",
            (0..100_000).map(|index| format!("f{index:06}.txt")),
        );
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        assert!(archive.search("zzzznomatch", 10, true).entries.is_empty());
        bench_median("search nomatch of 100k", 5, 7, || {
            archive.search("zzzznomatch", 10, true).entries.len()
        });
        std::fs::remove_file(&path).ok();
    }

    #[test]
    #[ignore]
    fn perf_archive_lookup_tail_100k() {
        let path = bench_zip(
            "bench-lookup.zip",
            (0..100_000).map(|index| format!("f{index:06}.txt")),
        );
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        let tail = "f099999.txt";
        assert_eq!(archive.size_of(tail), Some(1));
        bench_median("lookup tail of 100k", 200, 7, || {
            archive.source_of(tail).map_or(0, |source| source.len())
                + archive.size_of(tail).map_or(0, |size| size as usize)
        });
        std::fs::remove_file(&path).ok();
    }

    /// Manual benchmark: fetching one entry's bytes for a preview, first versus
    /// last, in a 100k-entry ZIP and a 20k-entry tar.gz. A ZIP fetch that
    /// re-parses the central directory pays for every entry on every
    /// selection; a tar fetch scans (and for .gz, inflates) from the start to
    /// the entry it wants.
    ///
    /// ```sh
    /// cargo test --release perf_archive_preview_tail -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore]
    fn perf_archive_preview_tail() {
        let zip_path = bench_zip(
            "bench-preview-tail.zip",
            (0..100_000).map(|index| format!("f{index:06}.txt")),
        );
        let archive = Archive::open(zip_path.clone(), String::new()).unwrap();
        let first_seek = archive.item("f000000.txt").and_then(|item| item.zip_seek);
        let tail_seek = archive.item("f099999.txt").and_then(|item| item.zip_seek);
        assert!(first_seek.is_some() && tail_seek.is_some());
        assert_eq!(
            read_entry_bounded(&zip_path, "f000000.txt", first_seek, 16).unwrap(),
            vec![b'x']
        );
        assert_eq!(
            read_entry_bounded(&zip_path, "f099999.txt", tail_seek, 16).unwrap(),
            vec![b'x']
        );
        bench_median("preview first of 100k zip", 20, 7, || {
            read_entry_bounded(&zip_path, "f000000.txt", first_seek, 16)
                .map_or(0, |bytes| bytes.len())
        });
        bench_median("preview tail of 100k zip", 20, 7, || {
            read_entry_bounded(&zip_path, "f099999.txt", tail_seek, 16)
                .map_or(0, |bytes| bytes.len())
        });
        std::fs::remove_file(&zip_path).ok();

        let tar_path = temp("bench-preview-tail.tar.gz");
        {
            let encoder = flate2::write::GzEncoder::new(
                File::create(&tar_path).unwrap(),
                flate2::Compression::default(),
            );
            let mut builder = tar::Builder::new(encoder);
            for i in 0..20_000 {
                let mut header = tar::Header::new_gnu();
                header.set_size(1);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, format!("f{i:05}.txt"), &b"x"[..])
                    .unwrap();
            }
            builder.finish().unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        assert_eq!(
            read_entry_bounded(&tar_path, "f00000.txt", None, 16).unwrap(),
            vec![b'x']
        );
        assert_eq!(
            read_entry_bounded(&tar_path, "f19999.txt", None, 16).unwrap(),
            vec![b'x']
        );
        bench_median("preview first of 20k tar.gz", 5, 7, || {
            read_entry_bounded(&tar_path, "f00000.txt", None, 16).map_or(0, |bytes| bytes.len())
        });
        bench_median("preview tail of 20k tar.gz", 5, 7, || {
            read_entry_bounded(&tar_path, "f19999.txt", None, 16).map_or(0, |bytes| bytes.len())
        });
        std::fs::remove_file(&tar_path).ok();
    }

    /// Times `write_entry` for one folder of 20,000 tiny entries in the archive
    /// at `archive_path`, built by the caller outside the timed region. Each
    /// sample extracts into a fresh folder and removes it again untimed, so
    /// what the samples measure is the extraction alone.
    fn bench_folder_extract(label: &str, archive_path: &Path) {
        if cfg!(debug_assertions) {
            eprintln!(
                "warning: perf_{label}_folder_extract_20k is running in a debug build \
                 (debug_assertions); timings will be inflated — rerun with --release \
                 for representative numbers"
            );
        }
        let archive = Archive::open(archive_path.to_path_buf(), String::new()).unwrap();
        let out_parent = temp(&format!("perf-{label}-folder-extract-out"));
        let _ = std::fs::remove_dir_all(&out_parent);
        std::fs::create_dir_all(&out_parent).unwrap();
        let mut samples = Vec::new();
        for sample in 0..3 {
            let out = out_parent.join(format!("sample{sample}"));
            let started = std::time::Instant::now();
            archive.write_entry("folder", &out).unwrap();
            samples.push(started.elapsed().as_secs_f64() * 1e3);
            std::hint::black_box(&out);
            std::fs::remove_dir_all(&out).unwrap();
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let _ = std::fs::remove_dir_all(&out_parent);
        eprintln!(
            "perf_{label}_folder_extract_20k (20000 tiny entries): median {median:.3} ms, \
             min {:.3} ms, max {:.3} ms ({} samples)",
            samples[0],
            samples[samples.len() - 1],
            samples.len()
        );
        std::hint::black_box(median);
    }

    /// Manual benchmark: extracting a ZIP folder of 20,000 tiny entries.
    /// A reader restarted per entry re-parses the central directory every
    /// time, so the folder extraction grows with the square of the count.
    ///
    /// ```sh
    /// cargo test --release perf_zip_folder_extract_20k -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_zip_folder_extract_20k() {
        let zip_path = temp("perf-zip-folder-extract.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            for i in 0..20_000 {
                writer
                    .start_file(
                        format!("folder/file{i:05}.txt"),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                writer.write_all(b"x").unwrap();
            }
            writer.finish().unwrap();
        }
        bench_folder_extract("zip", &zip_path);
        std::fs::remove_file(&zip_path).ok();
    }

    /// Manual benchmark, the control for `perf_zip_folder_extract_20k`:
    /// extracting a tar folder of the same 20,000 tiny entries, read in one
    /// pass over the archive.
    ///
    /// ```sh
    /// cargo test --release perf_tar_folder_extract_20k -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_tar_folder_extract_20k() {
        let tar_path = temp("perf-tar-folder-extract.tar");
        {
            let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
            for i in 0..20_000 {
                let mut header = tar::Header::new_gnu();
                header.set_size(1);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, format!("folder/file{i:05}.txt"), &b"x"[..])
                    .unwrap();
            }
            builder.finish().unwrap();
        }
        bench_folder_extract("tar", &tar_path);
        std::fs::remove_file(&tar_path).ok();
    }
}
