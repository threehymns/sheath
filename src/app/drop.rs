use super::{
    App, DragExport, Entry, FileDrag, PLACE_EDGE_BAND, PLACE_ROW_GAP, PLACE_ROW_HEIGHT, Transfer,
};
use crate::places::Section;
use rune::{
    DragItem, DragOperation, DragOutcome, DropDescription, DropDescriptionKind, DropFeedback,
    DropInfo, Icon, Tx,
};
use rune_kit::glyphs;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct PlaceAt {
    pub rect: [f32; 4],
    pub path: Option<PathBuf>,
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
// is the only reader. Thread-local because every window runs on the UI thread. The record
// names the drag's source window, so a sibling window's press or navigation clears only
// its own record and never erases another window's refusal.
thread_local! {
    static DROP_LEFT: std::cell::RefCell<(usize, Vec<PathBuf>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

fn record_left_global(owner: usize, paths: &[PathBuf]) {
    DROP_LEFT.with(|left| {
        let mut left = left.borrow_mut();
        if left.0 != owner {
            left.0 = owner;
            left.1.clear();
        }
        left.1.extend(paths.iter().cloned());
    });
}

fn take_left_global(owner: usize) -> Vec<PathBuf> {
    DROP_LEFT.with(|left| {
        let mut left = left.borrow_mut();
        if left.0 == owner {
            std::mem::take(&mut left.1)
        } else {
            Vec::new()
        }
    })
}

fn clear_left_global(owner: usize) {
    DROP_LEFT.with(|left| {
        let mut left = left.borrow_mut();
        if left.0 == owner {
            left.1.clear();
        }
    });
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

/// The window that published the own drag-out currently leaving the process, when one is
/// published: a drop target in a sibling window records its refusals against that source.
fn own_drag_global_owner() -> Option<usize> {
    OWN_DRAG.with(|own| {
        let own = own.borrow();
        (!own.1.is_empty()).then_some(own.0)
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

/// Sets a hovered-target slot: `Some(value)` while over, cleared only when the leaving
/// target is the one recorded, so a stale leave for an earlier target cannot clear a newer one.
fn set_hover<T: PartialEq>(slot: &mut Option<T>, over: bool, value: impl FnOnce() -> T) {
    if over {
        *slot = Some(value());
    } else if slot.as_ref().is_some_and(|current| current == &value()) {
        *slot = None;
    }
}

/// A path quoted for the terminal's shell: POSIX quoting on Unix, PowerShell's single
/// quotes on Windows (the pane's preferred shell), where a path is typed as an argument.
#[cfg(not(target_os = "windows"))]
fn terminal_quote(path: &str) -> String {
    super::files::shell_quote(path)
}

#[cfg(target_os = "windows")]
fn terminal_quote(path: &str) -> String {
    powershell_quote(path)
}

/// A path quoted for PowerShell: plain paths stay plain, anything else is single-quoted
/// with embedded quotes doubled. A comma is never plain: unquoted it separates arguments.
#[cfg(any(target_os = "windows", test))]
fn powershell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~' | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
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

/// A basename folded for collision planning, keeping non-UTF-8 names exact so two different
/// invalid byte sequences never fold together through replacement characters.
fn folded_os_name(name: &OsStr) -> String {
    match name.to_str() {
        Some(name) => super::files::folded_name(name),
        None => {
            #[cfg(unix)]
            {
                use std::fmt::Write;
                use std::os::unix::ffi::OsStrExt;
                let mut key = String::from("\u{0}");
                for byte in name.as_bytes() {
                    let _ = write!(key, "{byte:02x}");
                }
                key
            }
            #[cfg(not(unix))]
            {
                format!("\u{0}{}", name.to_string_lossy())
            }
        }
    }
}

/// The name a copy takes in `dir` when `name` is already held there: `name` itself when
/// free, otherwise the numbered `copy` form. The basename stays an `OsStr` so a name that
/// is not valid UTF-8 keeps its exact bytes through numbering.
fn copy_name(dir: &Path, name: &OsStr, is_dir: bool) -> OsString {
    if !crate::vfs::lexists(&dir.join(name)) {
        return name.to_os_string();
    }
    let Some(name_str) = name.to_str() else {
        let mut candidate = name.to_os_string();
        candidate.push(" copy");
        let mut n = 2;
        while crate::vfs::lexists(&dir.join(&candidate)) {
            candidate = name.to_os_string();
            candidate.push(format!(" copy {n}"));
            n += 1;
        }
        return candidate;
    };
    let (stem, extension) = if is_dir {
        (name_str, "")
    } else {
        match name_str.rfind('.') {
            Some(0) | None => (name_str, ""),
            Some(at) => name_str.split_at(at),
        }
    };
    let mut candidate = format!("{stem} copy{extension}");
    let mut n = 2;
    while crate::vfs::lexists(&dir.join(&candidate)) {
        candidate = format!("{stem} copy {n}{extension}");
        n += 1;
    }
    candidate.into()
}

/// Whether every carried item can land in `destination`, checked before a Move is offered
/// for it: the folder stands and is writable, every source is there, readable, and not
/// headed into itself or already home, and no arrival collides with a name already in the
/// destination or with another arrival in the batch. Deep folder contents are the transfer's
/// to meet. `canon_destination` is the destination canonicalized once by the caller (feedback
/// runs this per pointer move), and each source is stat'ed once here for every check below.
fn move_preflight(
    sources: &[PathBuf],
    destination: &Path,
    canon_destination: Option<&Path>,
) -> bool {
    let dest_meta = match crate::vfs::metadata(destination) {
        Ok(meta) if meta.is_dir() && !meta.permissions().readonly() => meta,
        _ => return false,
    };
    let mut planned: std::collections::HashSet<String> = std::collections::HashSet::new();
    sources.iter().all(|source| {
        let Ok(link_meta) = link_metadata(source) else {
            return false;
        };
        let Some(name) = source.file_name() else {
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
            && !crate::vfs::lexists(&destination.join(name))
            && planned.insert(folded_os_name(name))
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

/// Canonical destination plus a cache of each source folder's canonical form, so a batch
/// asking whether its items already sit in the destination canonicalizes each folder once.
struct OwnFolder {
    destination: PathBuf,
    canon_destination: Option<PathBuf>,
    parent_canon: std::collections::HashMap<PathBuf, Option<PathBuf>>,
}

impl OwnFolder {
    fn new(destination: &Path) -> Self {
        Self {
            destination: destination.to_path_buf(),
            canon_destination: crate::vfs::canonicalize(destination).ok(),
            parent_canon: std::collections::HashMap::new(),
        }
    }

    fn canon_destination(&self) -> Option<&Path> {
        self.canon_destination.as_deref()
    }

    fn holds(&mut self, path: &Path) -> bool {
        path.parent().is_some_and(|dir| {
            if dir == self.destination {
                return true;
            }
            let canon = self
                .parent_canon
                .entry(dir.to_path_buf())
                .or_insert_with(|| crate::vfs::canonicalize(dir).ok());
            match (canon.as_deref(), self.canon_destination.as_deref()) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            }
        })
    }
}

impl App {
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
            && (!super::files::same_folder(path, &self.cwd) || copy_held)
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
                if let Some(path) = &at.path
                    && (!super::files::same_folder(path, &self.cwd) || copy_held)
                {
                    drag.place = Some(path.clone());
                    drag.place_id = Some(id.clone());
                    // `at.path` is the place's folder — a file place's holding folder — so a
                    // file place is named by that folder here, as the drop lands there.
                    drag.target_name = self.places.get(id).map(|place| {
                        if place.is_volume() || at.path.as_deref() == Some(place.path.as_path()) {
                            place.name.clone()
                        } else {
                            at.path
                                .as_deref()
                                .map(crumb_name)
                                .unwrap_or_else(|| place.name.clone())
                        }
                    });
                    drag.op = self.resolve_transfer(drag, path, false);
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
            if !super::files::same_folder(path, &self.cwd) || copy_held {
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
        let local = (x - self.rows_view[0], y - self.rows_view[1] + scroll);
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
        self.drop_row_for(drag.row, path)
    }

    pub(super) fn drop_row_for(&self, row: Option<usize>, path: &Path) -> Option<usize> {
        if let Some(index) = row
            && self
                .listing
                .row(index)
                .is_some_and(|entry| entry.path.as_path() == path)
        {
            return row;
        }
        // Every visible row asks again in its version and its body: memoize the scan under
        // the listing version it ran against, so repeats are one comparison.
        let version = self.listing.version();
        let cached = {
            let cache = self.drop_row_cache.borrow();
            match &*cache {
                Some((v, p, row)) if *v == version && p.as_path() == path => Some(*row),
                _ => None,
            }
        };
        if let Some(row) = cached {
            return row;
        }
        let row = (0..self.listing.len())
            .find(|&i| self.listing.row(i).is_some_and(|entry| entry.path == path));
        *self.drop_row_cache.borrow_mut() = Some((version, path.to_path_buf(), row));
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
            .map(|path| terminal_quote(&super::files::copy_path(path)))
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

    /// Records where a sidebar row was laid out, and says whether what the drop indicator reads
    /// moved: false lets the layout report skip the view.
    pub fn set_place_at(
        &mut self,
        id: String,
        rect: [f32; 4],
        path: Option<PathBuf>,
        section: Section,
        index: usize,
    ) -> bool {
        let at = PlaceAt {
            rect,
            path,
            section,
            index,
        };
        match self.places_at.insert(id, at) {
            Some(old) => old.rect != rect || old.index != index || old.section != section,
            None => true,
        }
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
        let first = self.listing.selected_rows().next();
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
        // A selection of only files has no folder to anchor a descendant, so it skips the
        // helper's clone and ancestor walk.
        let items = if items.iter().any(|(_, _, is_dir)| *is_dir) {
            super::files::without_descendants(
                &items,
                |(path, _, _)| path.as_path(),
                |(_, _, is_dir)| *is_dir,
            )
        } else {
            items
        };
        let many = items.len() > 1;
        // Names are planned against the batch as well as the disk: two same-named hits from a
        // search would otherwise overwrite (or, for folders, half-delete) each other. The
        // target claims are folded names, as a paste's are.
        let mut planned: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut planned_targets: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut plan: Vec<(PathBuf, String, String)> = Vec::new();
        let mut existing: Option<std::collections::HashSet<String>> = None;
        // The destination is canonicalized once, and each source folder once, instead of
        // paying two canonicalize calls per selected row. Each source's link metadata is
        // read fresh so a stale listing flag cannot skip the containment check when a
        // file became a folder.
        let mut own_folders = OwnFolder::new(destination);
        for (path, name, is_dir) in &items {
            if let Ok(meta) = crate::vfs::symlink_metadata(path)
                && super::files::into_itself_canon(
                    path,
                    destination,
                    own_folders.canon_destination(),
                    &meta,
                )
            {
                self.error = Some(if many {
                    format!("The folder “{name}” can’t copy into itself or one of its folders.")
                } else {
                    "A folder can’t copy into itself or one of its folders.".into()
                });
                return false;
            }
            let own_folder = own_folders.holds(path);
            let folded = super::files::folded_name(name);
            if !own_folder && crate::vfs::lexists(&destination.join(name)) {
                self.error = Some(format!(
                    "An item named “{name}” already exists in “{}”.",
                    destination.display()
                ));
                return false;
            }
            if !planned.insert(folded) {
                self.error = Some(format!(
                    "Two items named “{name}” can’t both land in “{}”.",
                    destination.display()
                ));
                return false;
            }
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
                if self.is_scanning() {
                    self.deferred_error = Some((self.cwd.clone(), message.clone()));
                }
                self.error = Some(message);
                false
            }
        }
    }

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
        destination: Option<&Path>,
        destination_name: &str,
    ) -> DropFeedback {
        let edge = self.own_session_for(info.paths())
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
        match destination {
            Some(destination) => self.ext_drop_feedback(info, destination, destination_name, false),
            None => DropFeedback::none(),
        }
    }

    pub fn ext_row_hover(&mut self, id: &str, over: bool) {
        set_hover(&mut self.ext_drop_row, over, || id.to_owned());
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
        set_hover(&mut self.ext_drop_place, over, || id.to_owned());
    }

    pub fn ext_drive_hover(&mut self, id: &str, over: bool) {
        set_hover(&mut self.ext_drop_drive, over, || id.to_owned());
    }

    pub fn ext_crumb_hover(&mut self, path: &Path, over: bool) {
        set_hover(&mut self.ext_drop_crumb, over, || path.to_path_buf());
    }

    /// The rows a drag starting on row `pressed` carries out of the window: the whole
    /// selection when the pressed row is part of it, the row alone otherwise. A picker and an
    /// archive carry nothing — neither has a path another app could open.
    fn drag_out_rows(&self, pressed: &str) -> Option<Vec<&Entry>> {
        if self.pick.is_some() || self.in_archive() {
            return None;
        }
        // One walk in view order; otherwise the pressed row alone is found once.
        let mut rows = Vec::new();
        let mut pressed_selected = false;
        for entry in self.listing.selected_rows() {
            pressed_selected |= entry.id == pressed;
            rows.push(entry);
        }
        if pressed_selected {
            if rows.is_empty() { None } else { Some(rows) }
        } else {
            self.listing.find(pressed).map(|entry| vec![entry])
        }
    }

    /// The paths a drag starting on row `pressed` carries out of the window.
    pub fn drag_out_paths(&self, pressed: &str) -> Option<Vec<PathBuf>> {
        self.drag_out_rows(pressed)
            .map(|rows| rows.into_iter().map(|entry| entry.path.clone()).collect())
    }

    /// The drag-out payload set with each path's identity. Listing rows already carry the
    /// entry's own identity from the metadata read for the row, so a drag threshold does
    /// not stat every selected path again; links and rows without one fall back to a stat.
    fn drag_out_export(&self, pressed: &str) -> Option<DragExport> {
        let rows = self.drag_out_rows(pressed)?;
        Some(
            rows.into_iter()
                .map(|entry| {
                    let identity = entry.identity.or_else(|| file_identity(&entry.path));
                    (entry.path.clone(), identity)
                })
                .collect(),
        )
    }

    /// What a drag-out element offers the system once its press travels far enough: the
    /// pressed row's paths as files, movable or copyable by the target's choice, and welcome
    /// in this app's own windows too (its drop targets then do the landing, as for any
    /// outside drag).
    pub fn drag_out_item(&self, pressed: &str) -> Option<DragItem> {
        let export = self.drag_out_export(pressed)?;
        // The payload is built now, at the threshold: record exactly these paths (with
        // their identities) for the cleanup, whatever the selection does before the
        // drag-start action runs.
        record_export_snapshot(pressed, export.clone());
        let mut item = DragItem::new();
        for (path, _) in export {
            item = item.file(path);
        }
        Some(item.allow_move().within_app())
    }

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
        let owner = own_drag_global_owner().unwrap_or(self as *const Self as usize);
        record_left_global(owner, paths);
    }

    fn clear_drop_left_records(&mut self) {
        self.own_drop_left.clear();
        clear_left_global(self as *const Self as usize);
    }

    pub fn clear_own_drop_left(&mut self) {
        self.clear_drop_left_records();
        clear_own_drag_global(self as *const Self as usize);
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
        let exported = take_export_snapshot(pressed).or_else(|| self.drag_out_export(pressed));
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

    /// A drag-out ended. When the target moved the files it deletes nothing itself — the
    /// source owns the originals — so a moved outcome removes whatever still stands at the
    /// carried paths, except what this window's own drop targets refused, skipped or never
    /// reached (`own_drop_left`): a drop onto their own folder, or one that failed partway,
    /// must not become a deletion of the originals it left standing. A drop this window
    /// took under the move operation already renamed its share, and those old paths no
    /// longer stand to be removed.
    pub fn finish_external_drag(&mut self, pressed: &str, outcome: DragOutcome) {
        // An end answering a drag this window no longer owns (navigated away, a newer press
        // superseded it) deletes nothing: its paths would be read off today's listing, and
        // its cleanup must not disturb the newer session's state.
        if self.own_drag_pressed.as_deref() != Some(pressed) {
            return;
        }
        self.own_drag_out = false;
        self.own_drag_pressed = None;
        let exported = self.own_drag_exported.take();
        let mut left = std::mem::take(&mut self.own_drop_left);
        left.extend(take_left_global(self as *const Self as usize));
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
            if left
                .iter()
                .any(|left| super::files::same_folder(left, path))
            {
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
                match super::files::remove_entry(path) {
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
        let mut colliding_names: std::collections::HashSet<OsString> =
            std::collections::HashSet::new();
        let mut planned: std::collections::HashSet<String> = std::collections::HashSet::new();
        // One stat per source answers existence and the into-itself check, and the
        // destination and each source folder are canonicalized once instead of per source.
        let mut own_folders = OwnFolder::new(destination);
        for source in sources {
            let Some(name_os) = source.file_name() else {
                continue;
            };
            let name = name_os.to_string_lossy().into_owned();
            let Ok(meta) = crate::vfs::symlink_metadata(source) else {
                missing.push(name);
                continue;
            };
            if super::files::into_itself_canon(
                source,
                destination,
                own_folders.canon_destination(),
                &meta,
            ) {
                return refuse(
                    self,
                    "A folder can’t land inside itself or one of its folders.".into(),
                );
            }
            let own_folder = own_folders.holds(source);
            if op == Transfer::Move && !own_folder {
                let folded = folded_os_name(name_os);
                let repeated = !planned.insert(folded);
                if (crate::vfs::lexists(&destination.join(name_os)) || repeated)
                    && colliding_names.insert(name_os.to_os_string())
                {
                    colliding.push(name);
                }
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
            let Some(name_os) = source.file_name() else {
                continue;
            };
            let name = name_os.to_string_lossy().into_owned();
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
            let target = destination.join(name_os);
            let (target_name, target) = if !crate::vfs::lexists(&target) {
                (name.clone(), target)
            } else if op == Transfer::Move {
                error = Some(format!(
                    "An item named “{name}” already exists in “{}”.",
                    destination.display()
                ));
                self.record_drop_left(&sources[index..]);
                break;
            } else {
                let numbered = copy_name(destination, name_os, crate::vfs::is_dir(source));
                (
                    numbered.to_string_lossy().into_owned(),
                    destination.join(&numbered),
                )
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

#[cfg(test)]
mod tests {
    use super::{copy_name, folded_os_name, move_preflight, powershell_quote};
    use std::ffi::{OsStr, OsString};
    use std::fs;

    #[test]
    fn powershell_quoting_keeps_plain_paths_and_quotes_the_rest() {
        assert_eq!(
            powershell_quote(r"C:\Users\me\notes.md"),
            r"C:\Users\me\notes.md"
        );
        assert_eq!(
            powershell_quote(r"C:\Users\me\my notes.md"),
            r"'C:\Users\me\my notes.md'"
        );
        assert_eq!(
            powershell_quote(r"C:\Users\me\it's.txt"),
            r"'C:\Users\me\it''s.txt'"
        );
        assert_eq!(powershell_quote(r"C:\a,b"), r"'C:\a,b'");
    }

    #[test]
    fn move_preflight_refuses_destination_collisions_and_duplicate_basenames() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("dest");
        fs::create_dir(&destination).unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let one = a.join("one.txt");
        let two = b.join("one.txt");
        fs::write(&one, "one").unwrap();
        fs::write(&two, "two").unwrap();
        let free = a.join("free.txt");
        fs::write(&free, "free").unwrap();

        assert!(move_preflight(
            std::slice::from_ref(&free),
            &destination,
            None
        ));
        assert!(
            !move_preflight(&[one, two], &destination, None),
            "two arrivals with one basename cannot both land"
        );
        fs::write(destination.join("free.txt"), "taken").unwrap();
        assert!(
            !move_preflight(&[free], &destination, None),
            "a name already in the destination refuses the move"
        );
    }

    #[test]
    fn folded_os_name_keeps_non_utf8_names_apart() {
        assert_eq!(folded_os_name(OsStr::new("Notes.TXT")), "notes.txt");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let a = OsString::from_vec(b"bad\xff.txt".to_vec());
            let b = OsString::from_vec(b"bad\xfe.txt".to_vec());
            assert_ne!(folded_os_name(&a), folded_os_name(&b));
        }
    }

    #[cfg(unix)]
    #[test]
    fn copy_name_keeps_non_utf8_bytes_through_numbering() {
        use std::os::unix::ffi::OsStringExt;
        let dir = tempfile::tempdir().unwrap();
        let name = OsString::from_vec(b"bad\xff.txt".to_vec());
        fs::write(dir.path().join(&name), "one").unwrap();
        let numbered = copy_name(dir.path(), &name, false);
        assert_eq!(numbered, OsString::from_vec(b"bad\xff.txt copy".to_vec()));
        assert!(!dir.path().join(&numbered).exists());
    }
}
