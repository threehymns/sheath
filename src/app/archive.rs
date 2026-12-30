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
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// One ZIP member queued for streaming extraction: its central-directory index, the name it
/// was listed under, where it lands, and the mode and modification time to stamp on it.
type ZipTarget = (usize, String, PathBuf, Option<u32>, Option<SystemTime>);

/// One regular file queued for a batch extraction: the normalized inner name, the archive's
/// stored source name, where it lands, and the mode and time to stamp on it. ZIP targets carry
/// their central-directory index; tar targets leave it empty and are found by normalized name in
/// one pass.
struct BatchTarget {
    inner: String,
    source: String,
    zip_index: Option<usize>,
    target: PathBuf,
    mode: Option<u32>,
    modified: Option<SystemTime>,
}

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
        if archive_path_unsafe(&item.inner) {
            continue;
        }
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
                if archive_path_unsafe(&item.inner) {
                    return None;
                }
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
            if archive_path_unsafe(&item.inner) {
                continue;
            }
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
                    .split(|ch| ch == '/' || (cfg!(windows) && ch == '\\'))
                    .any(|part| part.starts_with('.'))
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
    /// Whether every item in the extraction plan is a regular file that can take the batch
    /// extraction path: no folder, link, special entry, unsafe path, missing item, or two
    /// differently cased leaf names whose folded collision order depends on the volume. The
    /// caller falls back to the per-entry loop when this returns false, so mixed plans keep
    /// their existing folder/link and partial-failure behavior exactly.
    pub(super) fn can_extract_regular_batch(&self, plan: &[(String, String, bool)]) -> bool {
        if plan.is_empty() {
            return false;
        }
        let mut folded_names: HashMap<String, String> = HashMap::new();
        for (inner, name, is_dir) in plan {
            if *is_dir || archive_path_unsafe(inner) {
                return false;
            }
            let Some(item) = self.item(inner) else {
                return false;
            };
            if item.is_dir
                || item.unsupported
                || item.symlink_target.is_some()
                || item.hardlink_target.is_some()
            {
                return false;
            }
            let folded = super::files::folded_name(name);
            if let Some(previous) = folded_names.insert(folded, name.clone())
                && previous != *name
            {
                return false;
            }
        }
        true
    }

    /// Extracts an all-regular-file plan with one archive open/pass, while keeping the old
    /// per-entry result and failure rules: names are numbered in plan order against the same
    /// destination snapshot, each file is claimed exclusively and stamped after writing, and a
    /// failure removes only the file that failed and stops before later entries. Returns the
    /// number of files already finished and the failure message.
    pub(super) fn write_regular_entries(
        &self,
        plan: &[(String, String, bool)],
        destination: &Path,
    ) -> Result<(), (usize, String)> {
        let existing = super::files::exact_listing(destination);
        let mut claimed: HashSet<String> = HashSet::new();
        let mut targets: Vec<BatchTarget> = Vec::with_capacity(plan.len());
        for (plan_index, (inner, name, is_dir)) in plan.iter().enumerate() {
            let Some(item) = self.item(inner) else {
                return Err((
                    plan_index,
                    format!("“{inner}” is no longer in the archive."),
                ));
            };
            let new_name = super::files::paste_name_claimed_snapshot(
                destination,
                name,
                *is_dir,
                &claimed,
                &existing,
            );
            claimed.insert(super::files::folded_name(&new_name));
            targets.push(BatchTarget {
                inner: item.inner.clone(),
                source: item.source.clone(),
                zip_index: item.zip_index,
                target: destination.join(new_name),
                mode: item.mode,
                modified: item.modified,
            });
        }
        match kind(&self.file) {
            Some(Format::Zip) => stream_zip_requests(&self.file, &targets),
            Some(Format::Tar(gz)) => stream_tar_requests(&self.file, gz, &targets),
            None => Err((0, "That file is not an archive.".into())),
        }
    }

    pub(super) fn write_entry(&self, inner: &str, to: &Path) -> Result<(), String> {
        match self.write_entry_inner(inner, to)? {
            0 => Ok(()),
            skipped => Err(format!(
                "Extracted “{}”, but {skipped} link(s) were skipped.",
                to.display()
            )),
        }
    }

    /// [`write_entry`](Self::write_entry)'s work, returning how many links were skipped.
    /// Cleanup on failure happens only after this call has claimed `to` exclusively, so a
    /// destination another process created first is never removed.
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
            let mut out = create_out(to)?;
            let result = self.stream_entry_into(inner, &mut out, to);
            drop(out);
            if let Err(error) = result.and_then(|()| apply_metadata(to, item.mode, item.modified)) {
                remove_created(to);
                return Err(error);
            }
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
        match self.write_folder_contents(inner, to, item, &subs) {
            Ok(skipped) => Ok(skipped),
            Err(error) => {
                remove_created(to);
                Err(error)
            }
        }
    }

    /// Writes a folder's members into `to`, which this call has already claimed exclusively.
    fn write_folder_contents(
        &self,
        inner: &str,
        to: &Path,
        item: &Item,
        subs: &[(&Item, String)],
    ) -> Result<usize, String> {
        let prefix = format!("{inner}/");
        let mut folders: Vec<(PathBuf, Option<u32>, Option<SystemTime>)> =
            vec![(to.to_path_buf(), item.mode, item.modified)];
        let mut hardlinks: Vec<(&Item, &String)> = Vec::new();
        let mut symlinks: Vec<(&Item, &String)> = Vec::new();
        let mut regulars: Vec<(&Item, String)> = Vec::new();
        for (sub, rel) in subs {
            if sub.symlink_target.is_some() {
                symlinks.push((*sub, rel));
            } else if sub.hardlink_target.is_some() {
                hardlinks.push((*sub, rel));
            } else if sub.is_dir {
                let target = to.join(rel);
                fs::create_dir_all(&target)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", target.display()))?;
                folders.push((target, sub.mode, sub.modified));
            } else {
                regulars.push((*sub, rel.clone()));
            }
        }
        // Regular content lands first, streamed in bounded chunks and claimed
        // exclusively. Each archive is read once for all of them: restarting a tar
        // reader per member would re-decompress everything before it, and restarting
        // a ZIP reader would re-parse its central directory per member.
        match kind(&self.file).expect("an open archive has a format") {
            Format::Tar(gz) => {
                let mut targets: BTreeMap<String, (PathBuf, Option<u32>, Option<SystemTime>)> =
                    BTreeMap::new();
                for (sub, rel) in &regulars {
                    targets.insert(sub.inner.clone(), (to.join(rel), sub.mode, sub.modified));
                }
                stream_tar_matches(&self.file, gz, &targets)?;
            }
            Format::Zip => {
                let mut targets: Vec<ZipTarget> = Vec::new();
                for (sub, rel) in &regulars {
                    let target = to.join(rel);
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|err| {
                            format!("Couldn’t create “{}”: {err}", parent.display())
                        })?;
                    }
                    let index = sub
                        .zip_index
                        .expect("a ZIP regular entry carries its index");
                    targets.push((index, sub.source.clone(), target, sub.mode, sub.modified));
                }
                if !targets.is_empty() {
                    stream_zip_matches(&self.file, &targets)?;
                }
            }
        }
        let mut skipped = 0;
        for (sub, rel) in hardlinks {
            let dest = to.join(rel);
            let target_inner = sub
                .hardlink_target
                .as_deref()
                .expect("a hardlink entry carries its target");
            let Some(target_rel) = target_inner.strip_prefix(&prefix) else {
                skipped += 1;
                continue;
            };
            if target_rel.is_empty() || archive_path_unsafe(target_rel) {
                skipped += 1;
                continue;
            }
            let source = to.join(target_rel);
            // Only a regular file this extraction made may be copied from: a link (none
            // exist yet) or a folder is not its content.
            if !fs::is_file(&source) || fs::is_symlink(&source) {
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
        for (sub, rel) in symlinks {
            let dest = to.join(rel);
            if fs::lexists(&dest) {
                return Err(already_exists(&dest));
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
            }
            let target = sub
                .symlink_target
                .as_deref()
                .expect("a symlink entry carries its target");
            if create_symlink(target, &dest)? {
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

    /// Streams one entry's bytes into `out`, which the caller has already claimed at `to`,
    /// in bounded chunks however large the entry declares itself: the declared size is
    /// checked against what arrived, but no total cap is imposed, so a large entry extracts
    /// without ever being held whole in memory.
    fn stream_entry_into(&self, inner: &str, out: &mut File, to: &Path) -> Result<(), String> {
        let source = self
            .source_of(inner)
            .ok_or_else(|| format!("“{inner}” is no longer in the archive."))?;
        match kind(&self.file).expect("an open archive has a format") {
            Format::Zip => stream_zip_entry(&self.file, &source, out, to),
            Format::Tar(gz) => stream_tar_entry(&self.file, gz, &source, out, to),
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
        Some(if cfg!(windows) {
            rest.to_string_lossy().replace('\\', "/")
        } else {
            rest.to_string_lossy().into_owned()
        })
    }

    /// Opens a row that names an archive, or an entry inside the open one. `false` leaves the row
    /// to the app's ordinary open: a folder to navigate, a file to the desktop.
    pub(super) fn open_archived_entry(&mut self, path: &Path, is_dir: bool) -> bool {
        if let Some(inner) = self.archive_inner(path) {
            if is_dir {
                let file = self
                    .archive
                    .as_ref()
                    .expect("archive_inner found the archive")
                    .file
                    .clone();
                self.navigate_archive(file, inner);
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
        self.show_archive_location(file, String::new());
    }

    /// Shows a folder inside an archive.
    pub(super) fn navigate_archive(&mut self, file: PathBuf, inner: String) {
        self.show_archive_location(file, inner);
    }

    /// Shows an archive location only once it opens: the archive is parsed before the
    /// location is pushed, so a corrupt archive reports its error without entering the
    /// history (or truncating the forward steps) as if the window had gone there.
    fn show_archive_location(&mut self, file: PathBuf, inner: String) {
        let location = Location::Archive {
            file: file.clone(),
            inner: inner.clone(),
        };
        if self.location() == location {
            self.reload();
            return;
        }
        match Archive::open(file.clone(), inner) {
            // Parked in `self.archive` for `show` to take: the archive is parsed
            // once for this navigation, not once to prove it opens and again to
            // show it.
            Ok(opened) => self.archive = Some(opened),
            Err(error) => {
                self.error = Some(format!("Couldn’t open “{}”: {error}", file.display()));
                return;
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
    /// archive file, the entry's name as the archive itself stored it, and the size the
    /// listing carries. Looking them up touches only the entries already in memory.
    pub(super) fn archived_text_source(&self, inner: &str) -> Option<(PathBuf, String, u64)> {
        let archive = self.archive.as_ref()?;
        let item = archive.file_item(inner)?;
        Some((archive.file.clone(), item.source.clone(), item.size))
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
        let scale = self.image_scale();
        Ok(self
            .previews
            .request_archive(path, modified, size, scale, &file, source))
    }

    /// Extracts one entry to the cache folder and hands it to the desktop, the way a file
    /// manager opens a file that lives inside an archive.
    pub(super) fn open_archived(&mut self, inner: &str) -> Result<(), String> {
        let archive = self.archive.as_ref().ok_or("No archive is open.")?;
        if archive_path_unsafe(inner) {
            return Err(format!(
                "“{inner}” names a place outside the extraction folder."
            ));
        }
        let file = archive.file.clone();
        let root = extracted_dir(&file)?;
        let target = archived_target_in(&root, inner)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
        }
        let (temp, mut out) = create_cache_file(&target)?;
        let result = archive.stream_entry_into(inner, &mut out, &temp);
        drop(out);
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = fs::rename(&temp, &target) {
            let _ = fs::remove_file(&temp);
            return Err(format!("Couldn’t write “{}”: {error}", target.display()));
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
/// inner name never overwrite each other. The cache lives under the user's state folder, never
/// the shared temp folder, and is created private to the user.
fn extracted_dir(file: &Path) -> Result<PathBuf, String> {
    let root = archive_cache_root()?;
    extracted_dir_in(&root, file)
}

fn extracted_dir_in(root: &Path, file: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    let name = file
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    let dir = root.join(format!("{:016x}-{name}", hasher.finish()));
    create_private_dir(&dir)?;
    Ok(dir)
}

/// The per-user folder extracted archive entries are cached under.
fn archive_cache_root() -> Result<PathBuf, String> {
    let base = crate::config::state_dir()
        .ok_or_else(|| "Couldn’t find a folder to cache extracted archive entries.".to_owned())?;
    let root = base.join("archives");
    create_private_dir(&root)?;
    Ok(root)
}

/// Creates `dir` as a folder only this user can enter, refusing a link or a file in its place.
#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(dir)
                .map_err(|err| format!("Couldn’t read “{}”: {err}", dir.display()))?;
            if !meta.is_dir() {
                return Err(format!("“{}” is not a folder.", dir.display()));
            }
            if meta.permissions().mode() & 0o077 != 0 {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                    .map_err(|err| format!("Couldn’t secure “{}”: {err}", dir.display()))?;
            }
            Ok(())
        }
        Err(err) => Err(format!("Couldn’t create “{}”: {err}", dir.display())),
    }
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
    }
    match std::fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(dir)
                .map_err(|err| format!("Couldn’t read “{}”: {err}", dir.display()))?;
            if !meta.is_dir() {
                return Err(format!("“{}” is not a folder.", dir.display()));
            }
            Ok(())
        }
        Err(err) => Err(format!("Couldn’t create “{}”: {err}", dir.display())),
    }
}

/// The cache path an archived entry opens from, refusing a path that would leave `root`.
fn archived_target_in(root: &Path, inner: &str) -> Result<PathBuf, String> {
    if archive_path_unsafe(inner) {
        return Err(format!(
            "“{inner}” names a place outside the extraction folder."
        ));
    }
    let mut target = root.to_path_buf();
    for part in inner.split('/').filter(|part| !part.is_empty()) {
        target.push(part);
    }
    Ok(target)
}

static CACHE_TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Creates a fresh temporary file beside `target` for the cache write to stream into, then
/// rename over `target`; an existing file or link at `target` is replaced, never followed.
fn create_cache_file(target: &Path) -> Result<(PathBuf, File), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("“{}” has no folder.", target.display()))?;
    for _ in 0..16 {
        let count = CACHE_TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!(
            ".sheath-{}-{count}-{:016x}.tmp",
            std::process::id(),
            random_token()
        );
        let temp = parent.join(name);
        match create_new_file(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("Couldn’t write “{}”: {err}", temp.display())),
        }
    }
    Err(format!(
        "Couldn’t write “{}”: no free temporary name.",
        target.display()
    ))
}

/// A per-call value from the standard library's randomly seeded hasher, for cache temp names.
fn random_token() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(std::process::id() as u64);
    hasher.finish()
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

fn tar_items(file: &Path, gz: bool) -> Result<Vec<Item>, String> {
    // Gzip cannot seek, so it keeps the streaming reader; an uncompressed tar can seek past
    // each entry, never reading the bytes before the one wanted.
    if gz {
        let reader = open_reader(file, gz)?;
        let mut archive = tar::Archive::new(reader);
        let entries = archive.entries().map_err(|err| err.to_string())?;
        tar_items_from(entries)
    } else {
        let handle = File::open(file).map_err(|err| err.to_string())?;
        let mut archive = tar::Archive::new(handle);
        let entries = archive.entries_with_seek().map_err(|err| err.to_string())?;
        tar_items_from(entries)
    }
}

fn tar_items_from<'a, R: Read + 'a>(
    entries: impl Iterator<Item = std::io::Result<tar::Entry<'a, R>>>,
) -> Result<Vec<Item>, String> {
    let mut items = BTreeMap::new();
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
            .and_then(|seconds| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)));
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
    let leaf = parts
        .pop()
        .expect("a non-empty inner path has a leaf")
        .to_owned();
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
    if let Some(existing) = items.get(&inner) {
        // A synthesized placeholder gives way to the explicit entry (its flags,
        // unsupported included); a second explicit entry under one normalized path is a
        // duplicate and fails the open instead of hiding one member. A non-folder entry
        // cannot replace a synthesized folder that already has children: those children
        // would be orphaned under a file.
        if existing.explicit {
            return Err(format!("duplicate entry “{inner}”"));
        }
        if !is_dir && has_children(items, &inner) {
            return Err(format!("duplicate entry “{inner}”"));
        }
    }
    items.insert(inner, entry);
    Ok(())
}

/// Whether any item in `items` sits below the folder `inner`.
fn has_children(items: &BTreeMap<String, Item>, inner: &str) -> bool {
    let prefix = format!("{inner}/");
    items
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(key, _)| key.starts_with(&prefix))
}

/// An archive's own path, with `/` separators and no `.` or `..` parts. An absolute path loses
/// its root, so an entry can never name a place outside the archive; a Windows drive (`C:` in
/// `C:\foo` or `C:/foo`) loses its drive the same way, so no part starts with one. A backslash
/// separates parts only on Windows, or in a path carrying a Windows drive; on Unix it is a
/// character a name can carry.
fn normalize(name: &str) -> String {
    let windows_drive =
        name.len() >= 2 && name.as_bytes()[0].is_ascii_alphabetic() && name.as_bytes()[1] == b':';
    let name = if cfg!(windows) || windows_drive {
        name.replace('\\', "/")
    } else {
        name.to_owned()
    };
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

/// Reads an entry's bytes up to `limit`. The declared size is untrusted: cap the
/// preallocation (a crafted header can claim exabytes) and let the read grow only as bytes
/// actually arrive; one byte past the limit is enough to refuse it.
fn read_bounded(reader: &mut impl Read, declared: u64, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(declared.min(8 * 1024 * 1024) as usize);
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large(limit));
    }
    Ok(bytes)
}

fn read_zip_bounded(file: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    let declared = entry.size();
    if declared > limit {
        return Err(too_large(limit));
    }
    read_bounded(&mut entry, declared, limit)
}

fn read_tar_bounded(file: &Path, gz: bool, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    if gz {
        let reader = open_reader(file, gz)?;
        let mut archive = tar::Archive::new(reader);
        let entries = archive.entries().map_err(|err| err.to_string())?;
        read_tar_bounded_from(entries, name, limit)
    } else {
        let handle = File::open(file).map_err(|err| err.to_string())?;
        let mut archive = tar::Archive::new(handle);
        let entries = archive.entries_with_seek().map_err(|err| err.to_string())?;
        read_tar_bounded_from(entries, name, limit)
    }
}

fn read_tar_bounded_from<'a, R: Read + 'a>(
    entries: impl Iterator<Item = std::io::Result<tar::Entry<'a, R>>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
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
        let bytes = read_bounded(&mut entry, declared, limit)?;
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
/// root component (the `C:` a member path can carry past the folder being extracted), a
/// parent step, or a drive-shaped segment, which is a prefix waiting at the join on Windows.
fn archive_path_unsafe(path: &str) -> bool {
    use std::path::Component;
    Path::new(path).components().any(|component| {
        matches!(
            component,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    }) || path
        .split(|ch| ch == '/' || (cfg!(windows) && ch == '\\'))
        .any(|part| {
            let bytes = part.as_bytes();
            bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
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

/// The file an entry streams into, claimed exclusively so an existing file or link at `to`
/// is never replaced or followed.
fn create_out(to: &Path) -> Result<File, String> {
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
    let mut done: BTreeSet<String> = BTreeSet::new();
    if gz {
        let reader = open_reader(file, gz)?;
        let mut archive = tar::Archive::new(reader);
        let entries = archive.entries().map_err(|err| err.to_string())?;
        stream_tar_matches_from(entries, targets, &mut done)?;
    } else {
        let handle = File::open(file).map_err(|err| err.to_string())?;
        let mut archive = tar::Archive::new(handle);
        let entries = archive.entries_with_seek().map_err(|err| err.to_string())?;
        stream_tar_matches_from(entries, targets, &mut done)?;
    }
    if let Some(missing) = targets.keys().find(|name| !done.contains(*name)) {
        return Err(format!("“{missing}” is no longer in the archive."));
    }
    Ok(())
}

fn stream_tar_matches_from<'a, R: Read + 'a>(
    entries: impl Iterator<Item = std::io::Result<tar::Entry<'a, R>>>,
    targets: &BTreeMap<String, (PathBuf, Option<u32>, Option<SystemTime>)>,
    done: &mut BTreeSet<String>,
) -> Result<(), String> {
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
        let mut out = create_out(target)?;
        copy_entry_chunks(&mut entry, &mut out, declared, target)?;
        drop(out);
        apply_metadata(target, *mode, *modified)?;
        done.insert(name);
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
/// Writes one regular file for the batch extraction, claiming the destination exclusively and
/// removing only a file this call created when copying or stamping fails.
fn write_regular_target<R: Read>(
    reader: &mut R,
    declared: Option<u64>,
    target: &Path,
    mode: Option<u32>,
    modified: Option<SystemTime>,
) -> Result<(), String> {
    if fs::lexists(target) {
        return Err(already_exists(target));
    }
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Couldn’t create “{}”: {err}", parent.display()))?;
    }
    let mut out = create_out(target, true)?;
    if let Err(error) = copy_entry_chunks(reader, &mut out, declared, target) {
        drop(out);
        remove_created(target);
        return Err(error);
    }
    drop(out);
    if let Err(error) = apply_metadata(target, mode, modified) {
        remove_created(target);
        return Err(error);
    }
    Ok(())
}

/// Streams a batch of ZIP regular-file targets out of one opened archive, in plan order. The
/// central directory is parsed once; each target is still sought by its listed position and
/// must carry the name it was listed under. Returns how many targets finished before a failure.
fn stream_zip_requests(file: &Path, targets: &[BatchTarget]) -> Result<(), (usize, String)> {
    let handle = File::open(file).map_err(|err| (0, err.to_string()))?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| (0, err.to_string()))?;
    for (done, target) in targets.iter().enumerate() {
        let Some(index) = target.zip_index else {
            return Err((
                done,
                format!("“{}” is no longer in the archive.", target.inner),
            ));
        };
        let mut entry = archive
            .by_index(index)
            .map_err(|err| (done, err.to_string()))?;
        if entry.name().map_err(|err| (done, err.to_string()))? != target.source.as_str() {
            return Err((
                done,
                format!("“{}” is no longer in the archive.", target.source),
            ));
        }
        let declared = entry.size();
        write_regular_target(
            &mut entry,
            Some(declared),
            &target.target,
            target.mode,
            target.modified,
        )
        .map_err(|err| (done, err))?;
    }
    Ok(())
}

/// Streams a batch of tar/tar.gz regular-file targets in one pass, keyed by normalized member
/// name. Duplicate member names are already rejected when the archive opens; the first matching
/// occurrence still wins if a future reader allows one. Returns how many targets finished before
/// a failure and names the first missing target in plan order.
fn stream_tar_requests(
    file: &Path,
    gz: bool,
    targets: &[BatchTarget],
) -> Result<(), (usize, String)> {
    let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, target) in targets.iter().enumerate() {
        if by_name.insert(target.inner.as_str(), index).is_some() {
            return Err((
                index,
                format!("“{}” is no longer in the archive.", target.inner),
            ));
        }
    }
    let reader = open_reader(file, gz).map_err(|err| (0, err.to_string()))?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| (0, err.to_string()))?;
    let mut done = vec![false; targets.len()];
    let mut finished = 0usize;
    for entry in entries {
        let mut entry = entry.map_err(|err| (finished, err.to_string()))?;
        let path = entry.path().map_err(|err| (finished, err.to_string()))?;
        let name = normalize(&path.to_string_lossy());
        let Some(&index) = by_name.get(name.as_str()) else {
            continue;
        };
        if done[index] {
            continue;
        }
        let target = &targets[index];
        let declared = entry.header().size().unwrap_or(0);
        let declared = if entry.header().entry_type() == tar::EntryType::GNUSparse {
            None
        } else {
            Some(declared)
        };
        write_regular_target(
            &mut entry,
            declared,
            &target.target,
            target.mode,
            target.modified,
        )
        .map_err(|err| (finished, err))?;
        done[index] = true;
        finished += 1;
    }
    if let Some(index) = (0..targets.len()).find(|&index| !done[index]) {
        return Err((
            finished,
            format!("“{}” is no longer in the archive.", targets[index].inner),
        ));
    }
    Ok(())
}

fn stream_zip_matches(file: &Path, targets: &[ZipTarget]) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    for (index, source, target, mode, modified) in targets {
        let mut entry = archive.by_index(*index).map_err(|err| err.to_string())?;
        if entry.name().map_err(|err| err.to_string())? != source.as_str() {
            return Err(format!("“{source}” is no longer in the archive."));
        }
        let declared = entry.size();
        let mut out = create_out(target)?;
        copy_entry_chunks(&mut entry, &mut out, Some(declared), target)?;
        drop(out);
        apply_metadata(target, *mode, *modified)?;
    }
    Ok(())
}

fn stream_zip_entry(file: &Path, name: &str, out: &mut File, to: &Path) -> Result<(), String> {
    let handle = File::open(file).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(handle).map_err(|err| err.to_string())?;
    let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
    let declared = entry.size();
    copy_entry_chunks(&mut entry, out, Some(declared), to)
}

fn stream_tar_entry(
    file: &Path,
    gz: bool,
    name: &str,
    out: &mut File,
    to: &Path,
) -> Result<(), String> {
    if gz {
        let reader = open_reader(file, gz)?;
        let mut archive = tar::Archive::new(reader);
        let entries = archive.entries().map_err(|err| err.to_string())?;
        stream_tar_entry_from(entries, name, out, to)
    } else {
        let handle = File::open(file).map_err(|err| err.to_string())?;
        let mut archive = tar::Archive::new(handle);
        let entries = archive.entries_with_seek().map_err(|err| err.to_string())?;
        stream_tar_entry_from(entries, name, out, to)
    }
}

fn stream_tar_entry_from<'a, R: Read + 'a>(
    entries: impl Iterator<Item = std::io::Result<tar::Entry<'a, R>>>,
    name: &str,
    out: &mut File,
    to: &Path,
) -> Result<(), String> {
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
        return copy_entry_chunks(&mut entry, out, declared, to);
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

    #[test]
    fn a_tar_mtime_past_the_system_time_range_does_not_panic() {
        let path = temp("mtime-overflow.tar");
        {
            let mut builder = tar::Builder::new(File::create(&path).unwrap());
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.set_mtime(u64::MAX);
            header.set_cksum();
            builder
                .append_data(&mut header, "file.txt", &b"x"[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        assert_eq!(
            archive.item("file.txt").unwrap().modified,
            None,
            "an mtime outside SystemTime's range is dropped, not a panic"
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn an_explicit_file_cannot_replace_a_synthesized_folder() {
        let path = temp("folder-conflict.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("a/b.txt", options).unwrap();
            writer.write_all(b"child").unwrap();
            writer.start_file("a", options).unwrap();
            writer.write_all(b"file").unwrap();
            writer.finish().unwrap();
        }
        let error = Archive::open(path.clone(), String::new())
            .err()
            .expect("the conflicting entry refuses the open");
        assert!(error.contains("duplicate entry"), "{error}");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn an_explicit_folder_takes_over_its_synthesized_placeholder() {
        let path = temp("folder-takeover.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("a/b.txt", options).unwrap();
            writer.write_all(b"child").unwrap();
            writer.add_directory("a/", options).unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        let folder = archive.item("a").unwrap();
        assert!(folder.is_dir && folder.explicit);
        assert!(archive.item("a/b.txt").is_some());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn drive_shaped_segments_are_unsafe_at_any_depth() {
        assert!(archive_path_unsafe("C:/Windows/win.ini"));
        assert!(archive_path_unsafe("dir/C:/evil"));
        assert!(archive_path_unsafe("dir/C:evil"));
        assert!(archive_path_unsafe("/etc/passwd"));
        assert!(archive_path_unsafe("a/../b"));
        assert!(!archive_path_unsafe("dir/file.txt"));
        assert!(!archive_path_unsafe("xa:b.txt"));
    }

    #[test]
    fn unsafe_entries_are_not_listed_or_searched() {
        let path = temp("unsafe.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("dir/C:/evil.txt", options).unwrap();
            writer.write_all(b"evil").unwrap();
            writer.start_file("dir/ok.txt", options).unwrap();
            writer.write_all(b"ok").unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), "dir".to_owned()).unwrap();
        let names: Vec<String> = archive.listing().into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["ok.txt"]);
        assert!(archive.search("evil", 10, true).entries.is_empty());
        assert_eq!(archive.children("dir"), 1);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_hardlink_with_a_drive_shaped_target_is_skipped() {
        let path = temp("hardlink-escape.tar");
        {
            let mut builder = tar::Builder::new(File::create(&path).unwrap());
            let mut header = tar::Header::new_gnu();
            header.set_size(0);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Link);
            header.set_link_name("pkg/C:/Windows/win.ini").unwrap();
            header.set_cksum();
            builder
                .append_data(&mut header, "pkg/copy.txt", &[][..])
                .unwrap();
            builder.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        let out = temp("hardlink-escape-out");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let error = archive.write_entry("pkg", &out.join("pkg")).unwrap_err();
        assert!(error.contains("1 link(s) were skipped"), "{error}");
        assert!(!out.join("pkg/copy.txt").exists());
        assert!(!out.join("pkg/C:").exists());
        std::fs::remove_dir_all(&out).ok();
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_failed_extraction_leaves_a_destination_it_did_not_claim() {
        let path = temp("existing-dest.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("file.txt", options).unwrap();
            writer.write_all(b"new").unwrap();
            writer.start_file("pkg/a.txt", options).unwrap();
            writer.write_all(b"a").unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        let out = temp("existing-dest-out");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let dest = out.join("file.txt");
        std::fs::write(&dest, "old").unwrap();
        let error = archive.write_entry("file.txt", &dest).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "old");

        let folder_dest = out.join("pkg");
        std::fs::create_dir(&folder_dest).unwrap();
        std::fs::write(folder_dest.join("keep.txt"), "keep").unwrap();
        let error = archive.write_entry("pkg", &folder_dest).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(folder_dest.join("keep.txt")).unwrap(),
            "keep"
        );
        std::fs::remove_dir_all(&out).ok();
        std::fs::remove_file(&path).ok();
    }

    #[cfg(unix)]
    #[test]
    fn cache_writes_do_not_follow_a_symlink_at_the_destination() {
        use std::os::unix::fs::symlink;
        let dir = temp("symlink-cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "precious").unwrap();
        let link = dir.join("entry.txt");
        symlink(&victim, &link).unwrap();
        let error = create_out(&link).unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");

        let (temp, mut out) = create_cache_file(&link).unwrap();
        out.write_all(b"new").unwrap();
        drop(out);
        std::fs::rename(&temp, &link).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "new");
        assert!(
            !std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the rename replaced the link itself"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn the_archive_cache_folder_is_private_and_never_a_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = temp("private-cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.join("link");
        symlink(&real, &link).unwrap();
        assert!(create_private_dir(&link).is_err(), "a symlink is refused");
        let cache = dir.join("cache");
        create_private_dir(&cache).unwrap();
        let mode = std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extracted_entries_live_under_the_private_cache_root() {
        let root = temp("cache-root");
        let _ = std::fs::remove_dir_all(&root);
        let first = extracted_dir_in(&root, Path::new("/tmp/some/bundle.zip")).unwrap();
        let second = extracted_dir_in(&root, Path::new("/tmp/other/bundle.zip")).unwrap();
        assert!(first.starts_with(&root));
        assert!(first.is_dir());
        assert_ne!(first, second);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn archived_targets_refuse_paths_that_leave_the_cache() {
        let root = Path::new("/cache/root");
        assert_eq!(
            archived_target_in(root, "dir/file.txt").unwrap(),
            root.join("dir").join("file.txt")
        );
        assert!(archived_target_in(root, "dir/C:/evil").is_err());
        assert!(archived_target_in(root, "dir/C:evil").is_err());
        assert!(archived_target_in(root, "../escape").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_unix_backslash_is_data_unless_the_path_carries_a_windows_drive() {
        assert_eq!(normalize("a\\.b/file.txt"), "a\\.b/file.txt");
        assert_eq!(normalize("C:\\bar\\baz.txt"), "bar/baz.txt");
    }

    #[cfg(unix)]
    #[test]
    fn a_unix_backslash_folder_is_not_hidden_in_search() {
        let path = temp("unix-backslash.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("a\\.b/file.txt", options).unwrap();
            writer.write_all(b"data").unwrap();
            writer.finish().unwrap();
        }
        let archive = Archive::open(path.clone(), String::new()).unwrap();
        let root: Vec<String> = archive.listing().into_iter().map(|e| e.name).collect();
        assert_eq!(root, vec!["a\\.b"]);
        let found = archive.search("file.txt", 10, false);
        assert_eq!(found.entries.len(), 1, "the file under a\\.b is not hidden");
        assert_eq!(found.entries[0].relative.as_deref(), Some("a\\.b"));
        assert!(
            !found.entries[0].hidden(),
            "the backslash folder is not hidden on Unix"
        );
        std::fs::remove_file(&path).ok();
    }

    // Benchmarks for the archive index scans. Fixtures are built before any timing, and
    // nothing asserts here: run `--release` and compare the printed medians.
    //
    // cargo test --release perf_archive_children_20k \
    //   perf_archive_search_nomatch_100k perf_archive_lookup_tail_100k \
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

    /// Manual benchmark: a tar whose last entry sits after a large member. Streaming
    /// `.entries()` reads and discards every preceding byte just to reach the end; seeking
    /// skips them. Run with:
    /// `cargo test --release perf_tar_late_entry_seek -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_tar_late_entry_seek() {
        let tar_path = temp("perf-tar-late-entry.tar");
        const BIG: u64 = 64 * 1024 * 1024;
        {
            let mut builder = tar::Builder::new(File::create(&tar_path).unwrap());
            let mut header = tar::Header::new_gnu();
            header.set_size(BIG);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "big.bin", std::io::repeat(0).take(BIG))
                .unwrap();
            let mut late = tar::Header::new_gnu();
            late.set_size(4);
            late.set_mode(0o644);
            late.set_cksum();
            builder
                .append_data(&mut late, "late.txt", &b"late"[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let at = std::time::Instant::now();
        let archive = Archive::open(tar_path.clone(), String::new()).unwrap();
        let open_ms = at.elapsed().as_secs_f64() * 1e3;
        assert!(archive.file_item("late.txt").is_some());
        let at = std::time::Instant::now();
        let bytes = read_entry_bounded(&tar_path, "late.txt", 64).unwrap();
        let read_ms = at.elapsed().as_secs_f64() * 1e3;
        assert_eq!(bytes, b"late");
        println!(
            "perf_tar_late_entry_seek open {open_ms:.4} ms, read late entry {read_ms:.4} ms \
             (archive bytes {BIG})"
        );
        std::fs::remove_file(&tar_path).ok();
    }
}
