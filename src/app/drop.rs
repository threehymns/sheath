use super::drag::PlaceAim;
use super::{
    App, DragExport, FILES, FileDrag, PLACE_EDGE_BAND, PLACE_ROW_GAP, PLACE_ROW_HEIGHT, Transfer,
};
use crate::places::Section;
use rune::{
    DragItem, DragOperation, DragOutcome, DropDescription, DropDescriptionKind, DropFeedback,
    DropInfo, Icon, Tx,
};
use rune_kit::glyphs;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct PlaceAt {
    pub rect: [f32; 4],
    pub path: PathBuf,
    // The name a drop on this row badges, computed once where the row is laid out
    // (the sidebar's probe already knows the folder a file place lands in), so an
    // aim mid-drag reads it instead of re-probing the place's folder per move.
    // `None` for a row seeded without one: the aim then falls back to the place.
    pub dest_name: Option<String>,
    pub section: Section,
    pub index: usize,
}

/// Where a drive row was laid out, and the folder it is mounted at (`None` while unmounted,
/// when the row takes no drop).
#[derive(Clone)]
pub struct DriveAt {
    pub rect: [f32; 4],
    pub path: Option<PathBuf>,
}

// Paths this process's drop targets refused, skipped or never reached during an own
// drag-out, shared across windows: a drop landing in a second Sheath window must protect
// its originals exactly as a same-window drop does, and the source window's moved cleanup
// is the only reader. Thread-local because every window runs on the UI thread.
thread_local! {
    static DROP_LEFT: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_left_global(paths: &[PathBuf]) {
    DROP_LEFT.with(|left| left.borrow_mut().extend(paths.iter().cloned()));
}

fn take_left_global() -> Vec<PathBuf> {
    DROP_LEFT.with(|left| std::mem::take(&mut *left.borrow_mut()))
}

// The paths the own drag-out currently leaving this process carries, shared across
// windows like `DROP_LEFT`: a drag that began in window A is over window B, which never
// set its own `own_drag_out`/`own_drag_pressed`, so B can only recognise it as Sheath's
// own — insert-a-place edges, the drive-copy rule — by matching the incoming paths
// against this record. It is published when the drag leaves its source window and
// cleared when that drag ends (see `clear_own_drop_left` and `finish_external_drag`),
// so an unrelated external drag never inherits it. The record names the publishing
// window: the clearing hooks run in every window (a press or a navigation in a sibling
// window must not end a drag it never started), so only the source window clears it.
thread_local! {
    static OWN_DRAG: std::cell::RefCell<(usize, Vec<PathBuf>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

fn record_own_drag_global(owner: usize, paths: &[PathBuf]) {
    OWN_DRAG.with(|own| *own.borrow_mut() = (owner, paths.to_vec()));
}

fn clear_own_drag_global(owner: usize) {
    OWN_DRAG.with(|own| {
        let mut own = own.borrow_mut();
        if own.0 == owner {
            own.1.clear();
        }
    });
}

/// Whether `paths` is the drag this process's own drag-out is carrying: every path in it
/// is one the source window published, spelled however the platform carried it.
fn own_drag_global_matches(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && OWN_DRAG.with(|own| {
            let own = own.borrow();
            !own.1.is_empty()
                && paths
                    .iter()
                    .all(|path| own.1.iter().any(|own| super::files::same_folder(own, path)))
        })
}

// The export a drag-out payload was built from, recorded when Rune asks for the payload
// (the drag threshold) because the drag-start action runs later, after queued actions
// may already have changed the selection. Thread-local, like `DROP_LEFT`, for the same
// one-UI-thread reason.
thread_local! {
    static DRAG_EXPORT: std::cell::RefCell<Option<(String, DragExport)>> =
        const { std::cell::RefCell::new(None) };
}

fn record_export_snapshot(pressed: &str, items: DragExport) {
    DRAG_EXPORT.with(|slot| *slot.borrow_mut() = Some((pressed.to_owned(), items)));
}

fn take_export_snapshot(pressed: &str) -> Option<DragExport> {
    DRAG_EXPORT.with(|slot| {
        let mut slot = slot.borrow_mut();
        match slot.take() {
            Some((owner, items)) if owner == pressed => Some(items),
            other => {
                *slot = other;
                None
            }
        }
    })
}

pub struct DragPreview {
    pub label: String,
    pub icon: &'static Icon,
    pub at: (f32, f32),
}

/// The name a crumb shows for `path`: its last part, or the root separator for the root.
fn crumb_name(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

fn inside(rect: [f32; 4], x: f32, y: f32) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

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

/// Whether every carried item can land in `destination`, checked before a Move is offered
/// for it: the folder stands and is writable, every source is there, readable, and not
/// headed into itself or already home. Deep folder contents are the transfer's to meet.
/// `canon_destination` is the destination canonicalized once by the caller (feedback runs this
/// per pointer move), and each source is stat'ed once here for every check below.
fn move_preflight(
    sources: &[PathBuf],
    destination: &Path,
    canon_destination: Option<&Path>,
) -> bool {
    let dest_meta = match crate::vfs::metadata(destination) {
        Ok(meta) if meta.is_dir() && !meta.permissions().readonly() => meta,
        _ => return false,
    };
    sources.iter().all(|source| {
        let Ok(link_meta) = link_metadata(source) else {
            return false;
        };
        !source
            .parent()
            .is_some_and(|dir| super::files::same_folder_canon(dir, destination, canon_destination))
            && !super::files::into_itself_canon(
                source,
                destination,
                canon_destination,
                &link_meta,
                // A same-volume rename never reads the file, so an unreadable one still
                // moves; readability only gates the cross-volume copy that must open it.
            )
            && (same_volume_preflight(&link_meta, &dest_meta, source, destination)
                || source_readable(source, &link_meta))
    })
}

#[cfg(not(target_arch = "wasm32"))]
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

/// The identity of the entry at `path` itself (a link's own, not its target's), for
/// telling a moved original from a replacement that took its path afterwards.
#[cfg(unix)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    crate::vfs::symlink_metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, OPEN_EXISTING,
    };
    // The entry itself, through a reparse-point handle so a link's own identity is read,
    // not its target's; the volume serial and 64-bit file index name it stably.
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        return None;
    }
    Some((
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

impl App {
    /// Whether `path` names the folder on screen, reusing `cwd`'s canonical form
    /// from the last aim at this `cwd`: a drag asks this of every target it passes,
    /// and canonicalizing both sides per move paid two walks of the disk for one
    /// question whose `cwd` half never changes mid-drag.
    fn same_folder_cwd(&self, path: &Path) -> bool {
        if path == self.cwd.as_path() {
            return true;
        }
        let mut cache = self.cwd_canon_cache.borrow_mut();
        let stale = cache.as_ref().is_none_or(|(cwd, _)| cwd != &self.cwd);
        if stale {
            *cache = Some((
                self.cwd.clone(),
                crate::vfs::canonicalize(&self.cwd).ok(),
            ));
        }
        let canon_cwd = cache.as_ref().and_then(|(_, canon)| canon.as_deref());
        super::files::same_folder_canon(path, &self.cwd, canon_cwd)
    }

    pub(super) fn aim_drag(&self, drag: &mut FileDrag) {
        // A picker changes nothing on disk: no folder or sidebar row is a drop target, though
        // the rows can still be swept and clicked.
        if self.pick.is_some() {
            drag.row = None;
            drag.row_path = None;
            drag.place = None;
            drag.place_id = None;
            drag.drive = None;
            drag.crumb = None;
            drag.terminal = false;
            drag.insert = None;
            drag.target_name = None;
            return;
        }
        // An archive is read-only, and its folders are not drop targets: nothing can be written
        // into a package.
        if self.in_archive() {
            drag.row = None;
            drag.row_path = None;
            drag.place = None;
            drag.place_id = None;
            drag.drive = None;
            drag.crumb = None;
            drag.terminal = false;
            drag.insert = None;
            drag.target_name = None;
            return;
        }
        let scroll = self.list_scroll();
        drag.row = None;
        drag.row_path = None;
        drag.place = None;
        drag.place_id = None;
        drag.drive = None;
        drag.crumb = None;
        drag.terminal = false;
        drag.insert = None;
        drag.target_name = None;
        drag.op = Transfer::Move;
        // The folder on screen is a target only under the copy key: a move there lands
        // nothing, a copy duplicates its items (numbered, as `copy_selection_into` lands them).
        #[cfg(target_os = "macos")]
        let copy_held = drag.mods.alt;
        #[cfg(not(target_os = "macos"))]
        let copy_held = drag.mods.ctrl;
        let (x, y) = drag.pointer;
        // A mounted drive is a drop target like a place, except it is never an insert point:
        // the whole row takes the drop, and the default there is a copy, because a drive is
        // another volume by construction.
        if let Some((id, at)) = self.drive_at(x, y)
            && let Some(path) = &at.path
            && self.drives.busy(id).is_none()
            // A rect from before a remount names a folder the drive is no longer at.
            && self.drives.find(id).and_then(|drive| drive.path()) == Some(path.as_path())
            && (!self.same_folder_cwd(path) || copy_held)
        {
            drag.place = Some(path.clone());
            drag.drive = Some(id.clone());
            drag.target_name = self.drives.find(id).map(|drive| drive.name.clone());
            drag.op = self.resolve_transfer(drag, path, true);
            return;
        }
        if let Some((id, at)) = self.place_at(x, y) {
            let edge = PLACE_EDGE_BAND;
            if (edge..=at.rect[3] - edge).contains(&(y - at.rect[1])) {
                // Mid-row, this aim used to ask the disk four times on every move: both
                // folders canonicalized, the place's folder probed twice to name it,
                // and the volumes compared. It resolves once per (row, folder, name,
                // cwd, modifiers, first source) and replays while that key stands —
                // a wiggle inside the row answers with comparisons alone, and any
                // key a move actually changes resolves from the live disk again.
                let source = self
                    .listing
                    .selected_rows()
                    .next()
                    .map(|entry| entry.path.clone());
                let replay = drag
                    .place_aim
                    .as_ref()
                    .filter(|aim| {
                        aim.id == *id
                            && aim.path == at.path
                            && aim.dest_name == at.dest_name
                            && aim.cwd == self.cwd
                            && aim.mods == drag.mods
                            && aim.source == source
                    })
                    .map(|aim| (aim.active, aim.op, aim.target_name.clone()));
                match replay {
                    Some((true, op, target_name)) => {
                        drag.place = Some(at.path.clone());
                        drag.place_id = Some(id.clone());
                        drag.target_name = target_name;
                        drag.op = op;
                    }
                    Some((false, _, _)) => {}
                    None => {
                        let active = !self.same_folder_cwd(&at.path) || copy_held;
                        let op = if active {
                            self.resolve_transfer(drag, &at.path, false)
                        } else {
                            Transfer::Move
                        };
                        // `at.path` is the place's folder — a file place's holding
                        // folder — so a file place is named by that folder here, as
                        // the drop lands there. The sidebar stored that name at
                        // layout; a row seeded without one falls back to the place,
                        // its folder bound once rather than probed per clause.
                        let target_name = if active {
                            match &at.dest_name {
                                Some(name) => Some(name.clone()),
                                None => self.places.get(id).map(|place| {
                                    let folder = place.folder();
                                    if folder == place.path {
                                        place.name.clone()
                                    } else {
                                        crumb_name(&folder)
                                    }
                                }),
                            }
                        } else {
                            None
                        };
                        if active {
                            drag.place = Some(at.path.clone());
                            drag.place_id = Some(id.clone());
                            drag.target_name = target_name.clone();
                            drag.op = op;
                        }
                        drag.place_aim = Some(PlaceAim {
                            id: id.clone(),
                            path: at.path.clone(),
                            dest_name: at.dest_name.clone(),
                            cwd: self.cwd.clone(),
                            mods: drag.mods,
                            source,
                            active,
                            op,
                            target_name,
                        });
                    }
                }
            } else {
                let index = if y - at.rect[1] < at.rect[3] * 0.5 {
                    at.index
                } else {
                    at.index + 1
                };
                drag.insert = Some((at.section, index));
            }
            return;
        }
        if x < self.rows_view[0] {
            for (section, rect) in &self.sections_at {
                if inside(*rect, x, y) {
                    drag.insert = Some((*section, self.insert_at(*section, y)));
                    return;
                }
            }
        }
        // An ancestor in the path bar takes the drop like any folder on the way up; the
        // current folder's own crumb is where the items already are.
        if let Some((path, _)) = self
            .crumbs_at
            .iter()
            .find(|(path, rect)| inside(**rect, x, y) && self.cwd.starts_with(path))
        {
            if !self.same_folder_cwd(path) || copy_held {
                drag.place = Some(path.clone());
                drag.crumb = Some(path.clone());
                drag.target_name = Some(crumb_name(path));
                drag.op = self.resolve_transfer(drag, path, false);
            }
            return;
        }
        // The terminal pane takes no files: a drop there types their paths at the prompt.
        // An open pane with no shell behind it yet refuses the drop outright — it must
        // not fall through to the folder rows laid out behind the pane.
        if self.term.is_open() && self.terminal_at.is_some_and(|rect| inside(rect, x, y)) {
            drag.terminal = self.term.accepts_input();
            return;
        }
        if !inside(self.rows_view, x, y) {
            return;
        }
        let local = (
            x - self.rows_view[0],
            y - self.rows_view[1] + scroll - self.overshoot(FILES),
        );
        let Some(index) = self.index_at(local) else {
            return;
        };
        if self.listing.row(index).is_some_and(|entry| {
            entry.is_dir && entry.path != self.cwd && !self.listing.is_selected(&entry.id)
        }) {
            drag.row = Some(index);
            drag.row_path = self.listing.row(index).map(|entry| entry.path.clone());
            if let Some(entry) = self.listing.row(index) {
                drag.target_name = Some(entry.name.clone());
                let path = entry.path.clone();
                drag.op = self.resolve_transfer(drag, &path, false);
            }
        }
    }

    /// What dropping the selection on `destination` does. A held modifier wins — Option (Alt
    /// elsewhere is checked as its platform's copy key) copies, the platform's move key moves —
    /// then a drive copies, then the volumes decide: the same volume moves, another copies,
    /// as Finder and Explorer have always read a drag.
    pub(crate) fn resolve_transfer(
        &self,
        drag: &FileDrag,
        destination: &Path,
        is_drive: bool,
    ) -> Transfer {
        #[cfg(target_os = "macos")]
        let (copy_key, move_key) = (drag.mods.alt, drag.mods.cmd);
        #[cfg(not(target_os = "macos"))]
        let (copy_key, move_key) = (drag.mods.ctrl, drag.mods.shift);
        if copy_key {
            return Transfer::Copy;
        }
        if move_key {
            return Transfer::Move;
        }
        if is_drive {
            return Transfer::Copy;
        }
        let source = self
            .listing
            .selected_rows()
            .next()
            .map(|entry| entry.path.clone());
        match source {
            Some(source) if !crate::vfs::same_volume_from_link(&source, destination) => {
                Transfer::Copy
            }
            _ => Transfer::Move,
        }
    }

    pub(super) fn drop_target(&self, drag: &FileDrag) -> Option<PathBuf> {
        if let Some(path) = &drag.place {
            return Some(path.clone());
        }
        // The cached aimed path still counts only while it names a folder: a refresh
        // that replaced the row with a file at the same path must not receive the drop.
        if let Some(path) = &drag.row_path {
            return crate::vfs::is_dir(path).then(|| path.clone());
        }
        let index = drag.row?;
        let entry = self.listing.row(index)?;
        entry.is_dir.then(|| entry.path.clone())
    }

    pub fn drop_row(&self) -> Option<usize> {
        let drag = self.file_drag.as_ref()?;
        // The highlight follows the folder aimed at, even if a reload has since reordered
        // the rows under the same index.
        let Some(path) = &drag.row_path else {
            return drag.row;
        };
        if let Some(index) = drag.row
            && self
                .listing
                .row(index)
                .is_some_and(|entry| &entry.path == path)
        {
            return drag.row;
        }
        // Every visible row asks again in its version and its body: memoize the scan under
        // the listing version it ran against, so repeats are one comparison.
        let version = self.listing.version();
        let cached = {
            let cache = self.drop_row_cache.borrow();
            match &*cache {
                Some((v, p, row)) if *v == version && p == path => Some(*row),
                _ => None,
            }
        };
        if let Some(row) = cached {
            return row;
        }
        let row = (0..self.listing.len())
            .find(|&i| self.listing.row(i).is_some_and(|entry| &entry.path == path));
        *self.drop_row_cache.borrow_mut() = Some((version, path.clone(), row));
        row
    }

    pub fn drop_place(&self) -> Option<&str> {
        self.file_drag
            .as_ref()
            .and_then(|drag| drag.place_id.as_deref())
    }

    pub fn drop_drive(&self) -> Option<&str> {
        self.file_drag
            .as_ref()
            .and_then(|drag| drag.drive.as_deref())
    }

    pub fn drop_crumb(&self) -> Option<&Path> {
        self.file_drag
            .as_ref()
            .and_then(|drag| drag.crumb.as_deref())
    }

    /// Records where a path-bar crumb was laid out, and says whether anything moved: false
    /// lets the layout report skip the view.
    pub fn set_crumb_at(&mut self, path: PathBuf, rect: [f32; 4]) -> bool {
        match self.crumbs_at.insert(path, rect) {
            Some(old) => old != rect,
            None => true,
        }
    }

    /// Records where the terminal pane was laid out.
    pub fn set_terminal_at(&mut self, rect: [f32; 4]) -> bool {
        let changed = self.terminal_at != Some(rect);
        self.terminal_at = Some(rect);
        changed
    }

    /// Types the selection's paths at the terminal's prompt, quoted for the shell and
    /// separated by spaces with a trailing one, as a drop on a terminal has always done: the
    /// command they belong to is the user's to finish.
    pub fn insert_paths_into_terminal(&mut self, paths: &[PathBuf]) {
        // Revalidated at the release: a pane whose shell has gone since the aim cannot
        // take paths, stale target or not.
        if paths.is_empty() || !self.term.accepts_input() {
            return;
        }
        let mut text = paths
            .iter()
            .map(|path| super::files::shell_quote(&super::files::copy_path(path)))
            .collect::<Vec<_>>()
            .join(" ");
        text.push(' ');
        self.term.set_focus(true);
        self.term.paste(&text);
        self.clear_error();
    }

    pub(super) fn insert_selection_into_terminal(&mut self) {
        let paths: Vec<PathBuf> = self
            .selected_ids()
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .map(|(path, _, _)| path)
            .collect();
        self.insert_paths_into_terminal(&paths);
    }

    fn place_at(&self, x: f32, y: f32) -> Option<(&String, &PlaceAt)> {
        self.places_at.iter().find(|(_, at)| inside(at.rect, x, y))
    }

    fn drive_at(&self, x: f32, y: f32) -> Option<(&String, &DriveAt)> {
        // A rect recorded for a drive since removed must not mask the live row sharing
        // it: only an entry the drives still report at that mountpoint is a target.
        self.drives_at.iter().find(|(id, at)| {
            inside(at.rect, x, y)
                && at.path.is_some()
                && self.drives.find(id).and_then(|drive| drive.path()) == at.path.as_deref()
        })
    }

    /// Records where a drive row was laid out, and says whether what the drop indicator reads
    /// moved: false lets the layout report skip the view.
    pub fn set_drive_at(&mut self, id: String, rect: [f32; 4], path: Option<PathBuf>) -> bool {
        let changed = match self.drives_at.get(&id) {
            Some(old) => old.rect != rect || old.path != path,
            None => true,
        };
        self.drives_at.insert(id, DriveAt { rect, path });
        changed
    }

    /// Records where a sidebar row was laid out, deriving the badge name from the place
    /// itself: its folder bound once here, at seeding, rather than probed by every aim
    /// that passes over the row. The sidebar passes the name its probe already computed
    /// to [`set_place_at_named`](Self::set_place_at_named) instead, asking the disk
    /// nothing more.
    pub fn set_place_at(
        &mut self,
        id: String,
        rect: [f32; 4],
        path: PathBuf,
        section: Section,
        index: usize,
    ) -> bool {
        let dest_name = self.places.get(&id).map(|place| {
            let folder = place.folder();
            if folder == place.path {
                place.name.clone()
            } else {
                crumb_name(&folder)
            }
        });
        self.set_place_at_named(id, rect, path, section, index, dest_name)
    }

    /// Records where a sidebar row was laid out, with the name a drop on it badges,
    /// and says whether what the drop indicator reads moved: false lets the layout
    /// report skip the view.
    pub fn set_place_at_named(
        &mut self,
        id: String,
        rect: [f32; 4],
        path: PathBuf,
        section: Section,
        index: usize,
        dest_name: Option<String>,
    ) -> bool {
        let changed = match self.places_at.get(&id) {
            Some(old) => {
                old.rect != rect
                    || old.path != path
                    || old.dest_name != dest_name
                    || old.index != index
                    || old.section != section
            }
            None => true,
        };
        self.places_at.insert(
            id,
            PlaceAt {
                rect,
                path,
                dest_name,
                section,
                index,
            },
        );
        changed
    }

    fn place_rows(&self, section: Section) -> Vec<&PlaceAt> {
        let mut rows: Vec<&PlaceAt> = self
            .places_at
            .values()
            .filter(|at| at.section == section)
            .collect();
        rows.sort_by_key(|at| at.index);
        rows
    }

    fn insert_at(&self, section: Section, y: f32) -> usize {
        self.place_rows(section)
            .iter()
            .filter(|at| at.rect[1] + at.rect[3] * 0.5 < y)
            .count()
    }

    pub fn place_insert(&self) -> Option<(Section, usize)> {
        self.file_drag.as_ref().filter(|drag| drag.dragging)?.insert
    }

    pub fn place_insert_line(&self) -> Option<[f32; 4]> {
        let (section, index) = self.place_insert()?;
        let rows = self.place_rows(section);
        let (rect, y) = match rows.get(index) {
            Some(at) => (at.rect, at.rect[1]),
            None => match rows.last() {
                Some(at) => (at.rect, at.rect[1] + at.rect[3] + PLACE_ROW_GAP),
                None => {
                    let rect = *self.sections_at.get(&section)?;
                    (rect, rect[1] + PLACE_ROW_HEIGHT + PLACE_ROW_GAP)
                }
            },
        };
        Some([rect[0], y - 1.0, rect[2], 2.0])
    }

    pub fn drag_preview(&self) -> Option<DragPreview> {
        // A picker has nowhere to put a dragged row: the rows are swept and clicked, and a
        // preview that said “Move…” would promise a change the dialog never makes. An archive
        // is read-only, so it promises nothing either.
        if self.pick.is_some() || self.in_archive() {
            return None;
        }
        let drag = self.file_drag.as_ref().filter(|drag| drag.dragging)?;
        let count = self.listing.selection_len();
        let first = self
            .selected_ids()
            .into_iter()
            .next()
            .and_then(|id| self.listing.find(&id));
        let icon = match first {
            Some(entry) if entry.is_dir => &glyphs::FOLDER,
            _ => &glyphs::FILE,
        };
        let name = first.map(|entry| entry.name.clone()).unwrap_or_default();
        // The badge names what the release would do: a verb and a destination over a target,
        // and no verb at all where nothing is aimed — a drag over empty space moves nothing,
        // and the badge must not promise otherwise.
        let label = if drag.terminal {
            if count == 1 {
                format!("Insert “{name}” path")
            } else {
                format!("Insert {count} paths")
            }
        } else {
            match drag.insert {
                Some((section, _)) if count <= 1 => format!("Add “{name}” to {}", section.title()),
                Some((section, _)) => format!("Add {count} items to {}", section.title()),
                None => {
                    let verb = match drag.op {
                        Transfer::Copy => "Copy",
                        Transfer::Move => "Move",
                    };
                    match (&drag.target_name, count) {
                        (Some(target), 1) => format!("{verb} “{name}” to “{target}”"),
                        (Some(target), _) => format!("{verb} {count} items to “{target}”"),
                        (None, 1) => format!("“{name}”"),
                        (None, _) => format!("{count} items"),
                    }
                }
            }
        };
        Some(DragPreview {
            label,
            icon,
            at: drag.pointer,
        })
    }

    /// Copies the selection into `destination`, keeping each item's name there. A collision
    /// elsewhere refuses the whole drop before anything is copied, as a move does: no
    /// half-copied batch and no silent numbering under the pointer. Into the folder an item
    /// already sits in — its own parent, wherever the window's folder is: a search hit dropped
    /// on its own folder, or the copy-drag onto a current-folder place, crumb or drive — its
    /// name is its own collision, so that copy numbers like a paste in place instead.
    pub fn copy_selection_into(&mut self, destination: &Path) -> bool {
        if self.archive_read_only() {
            return false;
        }
        let targets = self.selected_ids();
        if targets.is_empty() {
            return false;
        }
        let items: Vec<(PathBuf, String, bool)> = targets
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .collect();
        if items.is_empty() {
            return false;
        }
        // A folder and something inside it chosen together copy once, under the folder.
        let items = super::files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        let many = items.len() > 1;
        // Names are planned against the batch as well as the disk: two same-named hits from a
        // search would otherwise overwrite (or, for folders, half-delete) each other. The
        // target claims are folded names, as a paste's are.
        let mut planned: Vec<String> = Vec::new();
        let mut planned_targets: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut plan: Vec<(PathBuf, String, String)> = Vec::new();
        let mut existing: Option<std::collections::HashSet<String>> = None;
        for (path, name, is_dir) in &items {
            if super::files::into_itself(path, destination) {
                self.error = Some(if many {
                    format!("The folder “{name}” can’t copy into itself or one of its folders.")
                } else {
                    "A folder can’t copy into itself or one of its folders.".into()
                });
                return false;
            }
            let own_folder = path
                .parent()
                .is_some_and(|dir| super::files::same_folder(dir, destination));
            let folded = super::files::folded_name(name);
            if !own_folder && crate::vfs::lexists(&destination.join(name)) {
                self.error = Some(format!(
                    "An item named “{name}” already exists in “{}”.",
                    destination.display()
                ));
                return false;
            }
            if planned.contains(&folded) {
                self.error = Some(format!(
                    "Two items named “{name}” can’t both land in “{}”.",
                    destination.display()
                ));
                return false;
            }
            planned.push(folded);
            let target_name = if own_folder {
                let existing =
                    existing.get_or_insert_with(|| super::files::exact_listing(destination));
                super::files::paste_name_claimed_snapshot(
                    destination,
                    name,
                    *is_dir,
                    &planned_targets,
                    existing,
                )
            } else {
                name.clone()
            };
            let folded_target = super::files::folded_name(&target_name);
            if planned_targets.contains(&folded_target) {
                self.error = Some(format!(
                    "Two items named “{name}” can’t both land in “{}”.",
                    destination.display()
                ));
                return false;
            }
            planned_targets.insert(folded_target);
            plan.push((path.clone(), name.clone(), target_name));
        }
        let total = plan.len();
        let mut made: Vec<PathBuf> = Vec::new();
        for (path, name, target_name) in &plan {
            let target = destination.join(target_name);
            match super::files::copy_entry(path, &target) {
                Ok(()) => made.push(target),
                Err(err) => {
                    // All-or-nothing: remove only the copies this batch made, and name
                    // any that could not be removed instead of leaving the batch's
                    // half-landing ambiguous. The failed item's own partial copy, if
                    // its cleanup failed, is stuck alongside the earlier ones.
                    let mut stuck: Vec<String> = Vec::new();
                    if err
                        .to_string()
                        .contains("could not remove the partial copy")
                        && crate::vfs::lexists(&target)
                    {
                        stuck.push(target_name.clone());
                    }
                    stuck.extend(
                        made.iter()
                            .filter(|target| super::files::remove_copied_entry(target).is_err())
                            .map(|target| {
                                target
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| target.display().to_string())
                            }),
                    );
                    let failure = if stuck.is_empty() {
                        format!("Couldn’t copy “{name}”: {err}")
                    } else {
                        format!(
                            "Couldn’t copy “{name}”: {err}. These copies could not be removed: {}.",
                            stuck.join(", ")
                        )
                    };
                    // The count names only the copies still standing: the rest of the
                    // batch was rolled back above, so saying they copied would lie.
                    let standing = stuck.len();
                    let message =
                        super::sheets::batch_failure(standing, total, "Copied", "", failure);
                    self.error = Some(message.clone());
                    // The error is deferred only when a reload starts (so it survives
                    // that read landing); with nothing left behind, it simply shows.
                    if !stuck.is_empty() {
                        self.deferred_error = Some((self.cwd.clone(), message));
                        self.reload();
                    }
                    return false;
                }
            }
        }
        self.clear_error();
        // A successful copy settles this folder's last failure: clear its deferred
        // error so the reload this starts cannot restore the stale one.
        if self
            .deferred_error
            .as_ref()
            .is_some_and(|(folder, _)| folder == &self.cwd)
        {
            self.deferred_error = None;
        }
        self.reload();
        true
    }

    pub fn move_selection_into(&mut self, destination: &Path) -> bool {
        if self.archive_read_only() {
            return false;
        }
        let targets = self.selected_ids();
        if targets.is_empty() || destination == self.cwd {
            return false;
        }
        match self.move_targets(&targets, destination) {
            Ok(()) => {
                self.clear_error();
                true
            }
            Err(message) => {
                self.error = Some(message);
                false
            }
        }
    }

    // MARK: External drops, files arriving from another app's drag.

    /// Whether an external file drag may land here at all: a picker changes nothing, an
    /// archive is read-only, and an open sheet is a question being answered — nothing drops
    /// behind it.
    pub fn ext_drag_ok(&self) -> bool {
        self.pick.is_none() && !self.in_archive() && self.sheet.is_none()
    }

    /// The operation this target offers a file drag. Another app's drag copies unless the
    /// source's modifiers ask to move (the platform-resolved default); this window's own
    /// drag-out resolves as its internal drag does — the copy key copies, otherwise the
    /// volumes decide. The destination is named the way the platform names it under the
    /// drag image.
    pub fn ext_drop_feedback(
        &self,
        info: &DropInfo<'_>,
        destination: &Path,
        destination_name: &str,
        via_drive: bool,
    ) -> DropFeedback {
        if !self.ext_drag_ok() {
            return DropFeedback::none();
        }
        let operation = if self.own_session_for(info.paths()) {
            #[cfg(target_os = "macos")]
            let (copy_key, move_key) = (info.mods().alt, info.mods().cmd);
            #[cfg(not(target_os = "macos"))]
            let (copy_key, move_key) = (info.mods().ctrl, info.mods().shift);
            if copy_key {
                Some(DragOperation::Copy)
            } else if move_key {
                Some(DragOperation::Move)
            } else if via_drive {
                Some(DragOperation::Copy)
            } else if info
                .paths()
                .iter()
                .any(|p| crate::vfs::same_volume_from_link(p, destination))
            {
                Some(DragOperation::Move)
            } else {
                Some(DragOperation::Copy)
            }
        } else {
            info.default_operation()
        };
        // One canonical destination for this evaluation, threaded through every per-source
        // check below instead of re-resolving it per carried item on every pointer move.
        let canon_destination = (operation == Some(DragOperation::Move)
            && !info.paths().is_empty())
        .then(|| crate::vfs::canonicalize(destination).ok())
        .flatten();
        // Every carried item already sits in this folder: a move there lands nothing, and
        // offering one would negotiate a transfer that then no-ops, so it is refused —
        // but a copy there still lands, as a numbered duplicate, its arrivals numbering
        // downstream in `transfer_paths` as a paste in place does.
        if operation == Some(DragOperation::Move)
            && !info.paths().is_empty()
            && info.paths().iter().all(|p| {
                p.parent().is_some_and(|dir| {
                    super::files::same_folder_canon(dir, destination, canon_destination.as_deref())
                })
            })
        {
            return DropFeedback::none();
        }
        // A move is only offered when every item can land: the operation is settled with
        // the source before the drop runs, so a transfer that fails partway cannot take
        // its Move acknowledgement back, and a source that deletes on that acknowledgement
        // would take the unlanded originals with it. What cannot be promised as a move is
        // offered as a copy instead, which keeps every source standing.
        let operation = if operation == Some(DragOperation::Move)
            && !move_preflight(info.paths(), destination, canon_destination.as_deref())
        {
            info.allowed()
                .contains(DragOperation::Copy)
                .then_some(DragOperation::Copy)
        } else {
            operation
        };
        match operation {
            Some(DragOperation::Move) => DropFeedback::from(DragOperation::Move)
                .description(DropDescription::move_to(destination_name)),
            Some(_) => DropFeedback::from(DragOperation::Copy)
                .description(DropDescription::copy_to(destination_name)),
            None => DropFeedback::none(),
        }
    }

    /// The feedback a sidebar place row offers: at its edge an own drag inserts a place
    /// (the row's drop handler reads the same edge), so a non-moving operation stands
    /// there and a file already in the place's folder can still be bookmarked. In the
    /// row's center the ordinary rules hold, same-folder move no-op refusal included.
    pub fn ext_place_feedback(
        &self,
        info: &DropInfo<'_>,
        destination: &Path,
        destination_name: &str,
    ) -> DropFeedback {
        let edge = self.own_session()
            && info.point().is_some_and(|point| {
                point.y < PLACE_EDGE_BAND || point.y > point.h - PLACE_EDGE_BAND
            });
        if edge && info.allowed().contains(DragOperation::Copy) {
            // The operation stays Copy (non-moving, so the source keeps its files), but
            // the words say what the drop does here: bookmark, not copy.
            return DropFeedback::from(DragOperation::Copy).description(
                DropDescription::new(DropDescriptionKind::Copy, "Add to %1")
                    .insert(destination_name),
            );
        }
        self.ext_drop_feedback(info, destination, destination_name, false)
    }

    pub fn ext_row_hover(&mut self, id: &str, over: bool) {
        match over {
            true => self.ext_drop_row = Some(id.to_owned()),
            false if self.ext_drop_row.as_deref() == Some(id) => self.ext_drop_row = None,
            false => {}
        }
    }

    /// The rows a drag-out that began in this window carries, as listing ids: the selection
    /// when the pressed row is part of it, the pressed row alone otherwise.
    pub fn own_drag_ids(&self) -> Vec<String> {
        let Some(pressed) = &self.own_drag_pressed else {
            return Vec::new();
        };
        let selected = self.selected_ids();
        if selected.iter().any(|id| id == pressed) {
            selected
        } else {
            vec![pressed.clone()]
        }
    }

    pub fn ext_place_hover(&mut self, id: &str, over: bool) {
        match over {
            true => self.ext_drop_place = Some(id.to_owned()),
            false if self.ext_drop_place.as_deref() == Some(id) => self.ext_drop_place = None,
            false => {}
        }
    }

    pub fn ext_drive_hover(&mut self, id: &str, over: bool) {
        match over {
            true => self.ext_drop_drive = Some(id.to_owned()),
            false if self.ext_drop_drive.as_deref() == Some(id) => self.ext_drop_drive = None,
            false => {}
        }
    }

    pub fn ext_crumb_hover(&mut self, path: &Path, over: bool) {
        match over {
            true => self.ext_drop_crumb = Some(path.to_path_buf()),
            false if self.ext_drop_crumb.as_deref() == Some(path) => {
                self.ext_drop_crumb = None;
            }
            false => {}
        }
    }

    /// The paths a drag starting on row `pressed` carries out of the window: the whole
    /// selection when the pressed row is part of it, the row alone otherwise. A picker and an
    /// archive carry nothing — neither has a path another app could open.
    pub fn drag_out_paths(&self, pressed: &str) -> Option<Vec<PathBuf>> {
        if self.pick.is_some() || self.in_archive() {
            return None;
        }
        // One walk in view order, cloning paths only when the pressed row is among the
        // selected; otherwise the pressed row alone is found once.
        let mut rows = Vec::new();
        let mut pressed_selected = false;
        for entry in self.listing.selected_rows() {
            pressed_selected |= entry.id == pressed;
            rows.push(entry);
        }
        if pressed_selected {
            let paths: Vec<PathBuf> = rows.iter().map(|entry| entry.path.clone()).collect();
            if paths.is_empty() { None } else { Some(paths) }
        } else {
            self.listing
                .find(pressed)
                .map(|entry| vec![entry.path.clone()])
        }
    }

    /// What a drag-out element offers the system once its press travels far enough: the
    /// pressed row's paths as files, movable or copyable by the target's choice, and welcome
    /// in this app's own windows too (its drop targets then do the landing, as for any
    /// outside drag).
    pub fn drag_out_item(&self, pressed: &str) -> Option<DragItem> {
        let paths = self.drag_out_paths(pressed)?;
        // The payload is built now, at the threshold: record exactly these paths (with
        // their identities) for the cleanup, whatever the selection does before the
        // drag-start action runs.
        record_export_snapshot(
            pressed,
            paths
                .iter()
                .map(|path| (path.clone(), file_identity(path)))
                .collect(),
        );
        let mut item = DragItem::new();
        for path in paths {
            item = item.file(path);
        }
        Some(item.allow_move().within_app())
    }

    /// A drag-out ended. When the target moved the files it deletes nothing itself — the
    /// source owns the originals — so a moved outcome removes whatever still stands at the
    /// carried paths, except what this window's own drop targets refused, skipped or never
    /// reached (`own_drop_left`): a drop onto their own folder, or one that failed partway,
    /// must not become a deletion of the originals it left standing. A drop this window
    /// took under the move operation already renamed its share, and those old paths no
    /// longer stand to be removed.
    /// Whether a drag-out that began in this window is the drag over it now: both halves
    /// of the session state, so a flag stuck by a lost end cannot lend another app's drag
    /// this window's move semantics.
    pub fn own_session(&self) -> bool {
        self.own_drag_out && self.own_drag_pressed.is_some()
    }

    /// Whether the drag carrying `paths` is this process's own drag-out, from this
    /// window (`own_session`) or from a sibling window (the published paths match):
    /// either way Sheath's own operation resolution and place edges apply, never the
    /// platform default an alien drag gets.
    pub fn own_session_for(&self, paths: &[PathBuf]) -> bool {
        self.own_session() || own_drag_global_matches(paths)
    }

    /// Remembers paths a drop in this window left standing, for the moved cleanup.
    pub fn record_drop_left(&mut self, paths: &[PathBuf]) {
        self.own_drop_left.extend(paths.iter().cloned());
        record_left_global(paths);
    }

    fn clear_drop_left_records(&mut self) {
        self.own_drop_left.clear();
        take_left_global();
    }

    pub fn clear_own_drop_left(&mut self) {
        self.clear_drop_left_records();
        // The drag-out handle sets `own_drag_out`/`own_drag_pressed` and then calls
        // this (`on_drag_start` in the table), so an active session here is a drag
        // beginning: publish the paths it carries for the other windows. Every other
        // caller — a fresh press, a navigation — has already cleared the flags, so
        // it ends this window's record instead (a sibling window's clear leaves a
        // record it did not publish standing).
        let owner = self as *const Self as usize;
        if self.own_session() {
            let paths = self
                .own_drag_pressed
                .as_deref()
                .and_then(|pressed| self.drag_out_paths(pressed));
            match paths {
                Some(paths) => record_own_drag_global(owner, &paths),
                None => clear_own_drag_global(owner),
            }
        } else {
            clear_own_drag_global(owner);
        }
    }

    /// Adds `paths` as places at `index`: a sibling window's own-session edge drop,
    /// whose listing may hold none of the dragged rows (`add_places` reads ids off
    /// this window's listing), so the insertion is by path and saved as usual.
    pub fn add_places_by_paths(&mut self, section: Section, index: usize, paths: &[PathBuf]) {
        if self.pick.is_some() {
            return;
        }
        if self.places.insert(section, index, paths, &self.drives) {
            self.places.save();
            let error = self.places.error().map(str::to_owned);
            self.report_state(crate::places::FILE, error);
        }
    }

    /// Starts an own drag-out: the exported set is fixed now, with each path's file
    /// identity, so the moved cleanup at the end removes exactly what was handed out —
    /// never a selection this window grows while the receiver still holds the drag.
    pub fn begin_external_drag(&mut self, pressed: &str) {
        self.own_drag_out = true;
        self.own_drag_pressed = Some(pressed.to_owned());
        self.clear_drop_left_records();
        // The payload-time snapshot when there is one (it names what the receiver was
        // actually offered); otherwise the pressed row's paths as they stand now, resolved
        // once. Publish that same set for the sibling windows instead of resolving again.
        let exported = take_export_snapshot(pressed).or_else(|| {
            self.drag_out_paths(pressed).map(|paths| {
                paths
                    .into_iter()
                    .map(|path| {
                        let identity = file_identity(&path);
                        (path, identity)
                    })
                    .collect()
            })
        });
        let owner = self as *const Self as usize;
        match &exported {
            Some(items) => {
                let paths: Vec<PathBuf> = items.iter().map(|(path, _)| path.clone()).collect();
                record_own_drag_global(owner, &paths);
            }
            None => clear_own_drag_global(owner),
        }
        self.own_drag_exported = exported;
    }

    pub fn finish_external_drag(&mut self, pressed: &str, outcome: DragOutcome) {
        self.own_drag_out = false;
        let expected = self.own_drag_pressed.take();
        let exported = self.own_drag_exported.take();
        let mut left = std::mem::take(&mut self.own_drop_left);
        left.extend(take_left_global());
        // An end answering a drag this window no longer owns (navigated away, a newer press
        // superseded it) deletes nothing: its paths would be read off today's listing.
        if expected.as_deref() != Some(pressed) {
            return;
        }
        // This drag-out is over, wherever it landed: the cross-window record goes
        // with it, so no later alien drag of the same paths borrows its semantics.
        clear_own_drag_global(self as *const Self as usize);
        if outcome != DragOutcome::Moved {
            return;
        }
        // Only the recorded export is cleaned up. A session begun without recording (a
        // test driving the fields directly) falls back to the pressed row's paths.
        let recorded = exported.is_some();
        let items = match exported {
            Some(items) => items,
            None => match self.drag_out_paths(pressed) {
                Some(paths) => paths.into_iter().map(|path| (path, None)).collect(),
                None => return,
            },
        };
        let mut removed = false;
        let mut failures: Vec<String> = Vec::new();
        for (path, identity) in &items {
            if left.contains(path) {
                continue;
            }
            // An export recorded without an identity (the path was not there when the
            // payload was built) proves nothing about what stands there now: leave it.
            if recorded && identity.is_none() {
                continue;
            }
            // A path that now names a different entry — a replacement created after the
            // receiver moved (or read) the original — is not ours to remove.
            if identity.is_some() && file_identity(path) != *identity {
                continue;
            }
            if crate::vfs::lexists(path) {
                match super::files::remove_entry_checked(path) {
                    Ok(()) => removed = true,
                    Err(err) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        failures.push(format!("Couldn’t remove “{name}”: {err}"));
                    }
                }
            }
        }
        if !failures.is_empty() {
            let message = format!("{}.", failures.join("; "));
            self.deferred_error = Some((self.cwd.clone(), message.clone()));
            self.error = Some(message);
        }
        if removed {
            self.reload();
        }
    }

    /// Selects a row by id: the press a drag-out icon gets when the drag never starts.
    pub fn click_row_id(&mut self, id: &str, mods: rune::Mods, tx: &mut Tx) {
        if let Some(index) =
            (0..self.listing.len()).find(|&i| self.listing.row_id(i).is_some_and(|row| row == id))
        {
            self.click_row(index, mods, tx);
        }
    }

    /// Files dropped from another app into the folder on screen.
    pub fn drop_files_into_cwd(&mut self, files: &[PathBuf], tx: &Tx) {
        let cwd = self.cwd.clone();
        self.external_drop_into(files, &cwd, tx);
    }

    /// Files dropped from another app into `destination`, moving or copying as the drag's
    /// operation says. A copy whose name is already taken there numbers the arrival, as a
    /// paste does; a move refuses the whole batch on any such name, as an internal move
    /// does. Nothing is overwritten and the user is not asked mid-drag.
    pub fn external_drop_into(&mut self, sources: &[PathBuf], destination: &Path, tx: &Tx) {
        if !self.ext_drag_ok() {
            return;
        }
        let op = match tx.drop_operation() {
            Some(DragOperation::Move) => Transfer::Move,
            _ => Transfer::Copy,
        };
        // Dropped back by design: Rune reads `set_drop_operation` only during hover/move
        // (and `finish_drop` completes only a pending Ask), this handler holds `&Tx`, and
        // a landed drop has no channel back to its source to report failure on — so
        // `transfer_paths` refuses before anything moves instead of after.
        self.transfer_paths(sources, destination, op);
    }

    fn transfer_paths(&mut self, sources: &[PathBuf], destination: &Path, op: Transfer) -> bool {
        // Everything this call does not actually move is remembered for the source-side
        // moved cleanup, so a refused or no-op own drop can never delete its originals.
        let refuse = |this: &mut Self, message: String| -> bool {
            this.record_drop_left(sources);
            this.deferred_error = Some((this.cwd.clone(), message.clone()));
            this.error = Some(message);
            false
        };
        if !crate::vfs::is_dir(destination) {
            return refuse(self, format!("“{}” isn’t a folder.", destination.display()));
        }
        if crate::vfs::metadata(destination).is_ok_and(|meta| meta.permissions().readonly()) {
            return refuse(self, format!("“{}” isn’t writable.", destination.display()));
        }
        // Preflight every source before anything moves, so no partial transfer is dressed
        // up as success: each must still stand, none may swallow the destination, and a
        // move's every target name must be free on the disk and within the batch — the
        // same refusal an internal move makes. A copy numbers a taken name below, as a
        // paste does, and a move of an item already in the destination is the no-op the
        // source-side cleanup already guards, not a collision with itself.
        let mut missing: Vec<String> = Vec::new();
        let mut colliding: Vec<String> = Vec::new();
        let mut planned: Vec<String> = Vec::new();
        for source in sources {
            let Some(name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !crate::vfs::lexists(source) {
                missing.push(name);
                continue;
            }
            if super::files::into_itself(source, destination) {
                return refuse(
                    self,
                    "A folder can’t land inside itself or one of its folders.".into(),
                );
            }
            if op == Transfer::Move
                && !source
                    .parent()
                    .is_some_and(|dir| super::files::same_folder(dir, destination))
            {
                let folded = super::files::folded_name(&name);
                if (crate::vfs::lexists(&destination.join(&name)) || planned.contains(&folded))
                    && !colliding.contains(&name)
                {
                    colliding.push(name);
                }
                planned.push(folded);
            }
        }
        if !missing.is_empty() || !colliding.is_empty() {
            let quoted = |names: &[String]| {
                names
                    .iter()
                    .map(|name| format!("“{name}”"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let mut parts = Vec::new();
            if !missing.is_empty() {
                parts.push(format!(
                    "{} no longer {}.",
                    quoted(&missing),
                    if missing.len() == 1 {
                        "exists"
                    } else {
                        "exist"
                    }
                ));
            }
            if !colliding.is_empty() {
                parts.push(if colliding.len() == 1 {
                    format!(
                        "An item named {} already exists in “{}”.",
                        quoted(&colliding),
                        destination.display()
                    )
                } else {
                    format!(
                        "Items named {} already exist in “{}”.",
                        quoted(&colliding),
                        destination.display()
                    )
                });
            }
            return refuse(self, parts.join(" "));
        }
        let mut made: Vec<String> = Vec::new();
        let mut error = None;
        for (index, source) in sources.iter().enumerate() {
            let Some(name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !crate::vfs::lexists(source) {
                // Standing at preflight and gone by its turn: the batch stops here and
                // reports it, rather than landing the rest as a success.
                error = Some(format!("“{name}” no longer exists."));
                self.record_drop_left(&sources[index..]);
                break;
            }
            if op == Transfer::Move
                && source
                    .parent()
                    .is_some_and(|dir| super::files::same_folder(dir, destination))
            {
                self.record_drop_left(std::slice::from_ref(source));
                continue;
            }
            // The basename stays an `OsStr` for the collision check and the landing, so a
            // name that is not valid UTF-8 keeps its exact bytes when nothing collides;
            // the lossy form is only for messages and the made row's id.
            let Some(name_os) = source.file_name() else {
                continue;
            };
            let name = name_os.to_string_lossy().into_owned();
            let (target_name, target) = if !crate::vfs::lexists(&destination.join(name_os)) {
                (name.clone(), destination.join(name_os))
            } else {
                let numbered =
                    super::files::paste_name(destination, &name, crate::vfs::is_dir(source));
                let target = destination.join(&numbered);
                (numbered, target)
            };
            let result = match op {
                Transfer::Move => super::files::rename_or_copy(source, &target),
                Transfer::Copy => super::files::copy_entry(source, &target),
            };
            match result {
                Ok(()) => made.push(target_name),
                Err(err) => {
                    error = Some(format!("Couldn’t land “{name}”: {err}"));
                    self.record_drop_left(&sources[index..]);
                    break;
                }
            }
        }
        match &error {
            Some(message) => {
                self.deferred_error = Some((self.cwd.clone(), message.clone()));
            }
            None => {
                if self
                    .deferred_error
                    .as_ref()
                    .is_some_and(|(folder, _)| folder == &self.cwd)
                {
                    self.deferred_error = None;
                }
            }
        }
        self.error = error;
        if !made.is_empty() {
            if super::files::same_folder(destination, &self.cwd)
                || destination.starts_with(&self.cwd)
            {
                self.pending_select = Some((
                    made.iter()
                        .map(|name| self.id_for_made(destination, name))
                        .collect(),
                    false,
                ));
            }
            self.reload();
        }
        self.error.is_none()
    }
}
