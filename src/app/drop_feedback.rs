//! External-drop feedback evaluation: the per-pointer-move preflight a Move offer depends
//! on, and the memo that keeps repeated moves over one hovered target from re-running it.
//! Split out of `drop` (the external-drop handlers stay there); everything here is the
//! stat-and-canonicalize work `ext_drop_feedback` used to redo on every move.

use rune::{DragOperations, DropFeedback, DropInfo, FileDragId, Mods};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The metadata of the entry at `path` itself: `symlink_metadata` natively, `metadata` in the
/// browser tree (which holds no links, so the two spellings answer alike there).
fn link_metadata(path: &Path) -> std::io::Result<crate::vfs::Metadata> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::vfs::symlink_metadata(path)
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::vfs::metadata(path)
    }
}

/// [`crate::vfs::same_volume_from_link`] over metadata the caller already holds, for the
/// preflight that has asked after both sides: on Unix the volume is the device pair, which the
/// link and destination metadata already carry.
#[cfg(unix)]
fn same_volume_preflight(
    link_meta: &crate::vfs::Metadata,
    dest_meta: &crate::vfs::Metadata,
    _source: &Path,
    _destination: &Path,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    link_meta.dev() == dest_meta.dev()
}

#[cfg(not(unix))]
fn same_volume_preflight(
    _link_meta: &crate::vfs::Metadata,
    _dest_meta: &crate::vfs::Metadata,
    source: &Path,
    destination: &Path,
) -> bool {
    crate::vfs::same_volume_from_link(source, destination)
}

/// For each carried path, whether its parent folder already is `destination` (canonical
/// forms compared where the caller computed one): one canonicalization per distinct
/// parent spelling, however many carried paths share it — a 1,000-file drag from one
/// folder canonicalized that folder 1,000 times per evaluation before this.
pub(super) fn parents_home(
    sources: &[PathBuf],
    destination: &Path,
    canon_destination: Option<&Path>,
) -> Vec<bool> {
    let mut memo: HashMap<&Path, bool> = HashMap::new();
    sources
        .iter()
        .map(|source| match source.parent() {
            Some(dir) => {
                if let Some(home) = memo.get(dir) {
                    *home
                } else {
                    let home = super::files::same_folder_canon(
                        dir,
                        destination,
                        canon_destination,
                    );
                    memo.insert(dir, home);
                    home
                }
            }
            None => false,
        })
        .collect()
}

/// Whether every carried item can land in `destination`, checked before a Move is offered
/// for it: the folder stands and is writable, every source is there, readable, and not
/// headed into itself or already home. Deep folder contents are the transfer's to meet.
/// `canon_destination` is the destination canonicalized once by the caller, each source is
/// stat'ed once here for every check below, and `parents_home[i]` is the caller-computed
/// already-home verdict for `sources[i]` — re-asking it here (as this used to) re-ran the
/// same-folder canonicalizations feedback had just paid for.
pub(super) fn move_preflight(
    sources: &[PathBuf],
    destination: &Path,
    canon_destination: Option<&Path>,
    parents_home: &[bool],
) -> bool {
    let dest_meta = match crate::vfs::metadata(destination) {
        Ok(meta) if meta.is_dir() && !meta.permissions().readonly() => meta,
        _ => return false,
    };
    sources.iter().enumerate().all(|(index, source)| {
        let Ok(link_meta) = link_metadata(source) else {
            return false;
        };
        !parents_home.get(index).copied().unwrap_or(false)
            && !super::files::into_itself_canon(source, destination, canon_destination, &link_meta)
            // A same-volume rename never reads the file, so an unreadable one still
            // moves; readability only gates the cross-volume copy that must open it.
            && (same_volume_preflight(&link_meta, &dest_meta, source, destination)
                || source_readable(source, &link_meta))
    })
}

#[cfg(unix)]
fn source_readable(_source: &Path, meta: &crate::vfs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    // Only a regular file is probed: a folder, link, or anything else must not block
    // (a fifo) or fail the check for the transfer's own sake. Readability is read off
    // the mode bits of the link metadata already fetched for this source — any read bit
    // stands for readable — instead of opening the file: an open also answers to ACLs
    // and locks the bits cannot see, so this stays the advisory half of the check (the
    // transfer itself opens, and refuses, at drop time).
    !meta.file_type().is_file() || (meta.permissions().mode() & 0o444) != 0
}

#[cfg(not(any(unix, target_arch = "wasm32")))]
fn source_readable(source: &Path, meta: &crate::vfs::Metadata) -> bool {
    // Only a regular file is opened: a folder, link, or anything else must not block
    // (a fifo) or fail the check for the transfer's own sake.
    if meta.file_type().is_file() {
        std::fs::File::open(source).is_ok()
    } else {
        true
    }
}

#[cfg(target_arch = "wasm32")]
fn source_readable(_source: &Path, _meta: &crate::vfs::Metadata) -> bool {
    true
}

/// The last external-drop feedback verdict this window computed, with every input it was
/// computed from: the drag session, destination (and the name it is described by), the
/// carried paths, the modifiers and allowed operations, the drive flag, this window's
/// own-session flag, and the published own-drag record's generation. Pointer moves within
/// one hover repeat those inputs exactly, so a hit answers in comparisons alone where a
/// miss pays a stat and a canonicalization per carried path; any input changing is a miss
/// and recomputes. One entry only, like `drop_row_cache`: alternating targets simply
/// recompute, which is what a first arrival at each costs anyway.
pub(super) struct ExtDropMemo {
    drag: FileDragId,
    destination: PathBuf,
    destination_name: String,
    paths: Vec<PathBuf>,
    mods: Mods,
    allowed: DragOperations,
    via_drive: bool,
    own_session: bool,
    own_generation: u64,
    verdict: DropFeedback,
}

impl ExtDropMemo {
    pub(super) fn new(
        info: &DropInfo<'_>,
        destination: &Path,
        destination_name: &str,
        via_drive: bool,
        own_session: bool,
        own_generation: u64,
        verdict: DropFeedback,
    ) -> Self {
        Self {
            drag: info.drag_id(),
            destination: destination.to_path_buf(),
            destination_name: destination_name.to_owned(),
            paths: info.paths().to_vec(),
            mods: info.mods(),
            allowed: info.allowed(),
            via_drive,
            own_session,
            own_generation,
            verdict,
        }
    }

    pub(super) fn verdict_for(
        &self,
        info: &DropInfo<'_>,
        destination: &Path,
        destination_name: &str,
        via_drive: bool,
        own_session: bool,
        own_generation: u64,
    ) -> Option<DropFeedback> {
        (self.drag == info.drag_id()
            && self.destination == destination
            && self.destination_name == destination_name
            && self.paths == info.paths()
            && self.mods == info.mods()
            && self.allowed == info.allowed()
            && self.via_drive == via_drive
            && self.own_session == own_session
            && self.own_generation == own_generation)
            .then(|| self.verdict.clone())
    }
}
