//! The picker's memoized readings and the one-stat reading of a typed path: what a
//! frame recomputes least, and the stat the typed branches share.

use super::{Mode, Pick};
use crate::app::App;
use std::path::{Path, PathBuf};

/// The answer, mirror and typed-folder reading from one state of the picker, keyed on
/// everything they are computed from. A frame that changed none of these reuses the
/// entry; a folder change on disk arrives as a listing reload, which bumps the listing
/// version in the key. A reading taken from the disk also stamps the paths it consulted
/// (see `disk`), so a path created, deleted or replaced since stays out of the entry
/// even when no key field changed: a path outside the listed folder never reloads it.
/// Readings fill lazily, each when first asked for.
pub(super) struct PickMemo {
    text: String,
    mirror: String,
    typed: bool,
    pristine: bool,
    name_bytes: Option<PathBuf>,
    filter: usize,
    mode: Mode,
    multiple: bool,
    cwd: PathBuf,
    shown_hidden: bool,
    listing: u64,
    selection: u64,
    pub(super) answer: Option<Vec<PathBuf>>,
    pub(super) mirror_name: Option<String>,
    typed_dir: Option<bool>,
    /// Every path a stored reading consulted the disk about, with the file- and
    /// folder-ness that consultation saw. `memo_matches` re-stats these — one stat
    /// per path the answer actually depended on, none for a reading the rows alone
    /// gave — so the disk state Accept sees is the disk state now.
    disk: Vec<(PathBuf, bool, bool)>,
}

impl PickMemo {
    fn new(app: &App, pick: &Pick) -> PickMemo {
        PickMemo {
            text: pick.name.text.clone(),
            mirror: pick.mirror.clone(),
            typed: pick.typed,
            pristine: pick.name.is_pristine(),
            name_bytes: pick.name_bytes.clone(),
            filter: pick.filter,
            mode: pick.mode,
            multiple: pick.multiple,
            cwd: app.cwd.clone(),
            shown_hidden: app.show_hidden,
            listing: app.listing.version(),
            selection: app.listing.selection_version(),
            answer: None,
            mirror_name: None,
            typed_dir: None,
            disk: Vec::new(),
        }
    }
}

/// The file- and folder-ness one `metadata` of `path` sees now: the stamp a disk
/// reading is validated against, and the reading a stamp is taken from.
fn disk_state(path: &Path) -> (bool, bool) {
    let meta = crate::vfs::metadata(path).ok();
    (
        meta.as_ref().is_some_and(|meta| meta.is_file()),
        meta.as_ref().is_some_and(|meta| meta.is_dir()),
    )
}

/// Whether `memo` was computed for the state `app` and its picker stand in now,
/// disk included: every stamped path must still be the file or folder it was when
/// the reading that consulted it was taken.
fn memo_matches(memo: &PickMemo, app: &App, pick: &Pick) -> bool {
    memo.text == pick.name.text
        && memo.mirror == pick.mirror
        && memo.typed == pick.typed
        && memo.pristine == pick.name.is_pristine()
        && memo.name_bytes == pick.name_bytes
        && memo.filter == pick.filter
        && memo.mode == pick.mode
        && memo.multiple == pick.multiple
        && memo.cwd == app.cwd
        && memo.shown_hidden == app.show_hidden
        && memo.listing == app.listing.version()
        && memo.selection == app.listing.selection_version()
        && memo
            .disk
            .iter()
            .all(|(path, is_file, is_dir)| disk_state(path) == (*is_file, *is_dir))
}

/// The paths the answer for `pick` in `app` consults the disk about: the typed path
/// an Open or Folder reading turns on, and for a Save the named path, the path the
/// filter's extension makes of it, each one's parent folder, and the request's own
/// bytes when it gave them — every path whose file- or folder-ness the answer in
/// `name` branches on. A reading the rows alone gave consults nothing, so it stamps
/// nothing and stays a pure memo hit.
fn answer_disk_paths(app: &App, pick: &Pick) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    match pick.mode {
        Mode::Open | Mode::Folder => {
            if pick.typed_now() && !pick.name.text.trim().is_empty() {
                push(super::name::typed_path(&app.cwd, &pick.name.text));
            }
        }
        Mode::Save => {
            // The row a click chose answers by its own path, wherever it lies: no
            // disk reading stands behind it, as in `pick_save_answer`.
            let mirrored = !pick.typed_now()
                && !pick.mirror.is_empty()
                && app
                    .selected_entry()
                    .is_some_and(|entry| !entry.is_dir && entry.name == pick.mirror);
            if !mirrored {
                if !pick.name.text.trim().is_empty() {
                    // The named path itself, and the folder a Save must land in.
                    let typed = super::name::typed_path(&app.cwd, &pick.name.text);
                    if let Some(parent) = typed.parent() {
                        push(parent.to_path_buf());
                    }
                    push(typed);
                    let named = super::save_name(&pick.name.text, pick.filter());
                    if !named.is_empty() {
                        let named_path = super::name::typed_path(&app.cwd, &named);
                        if let Some(parent) = named_path.parent() {
                            push(parent.to_path_buf());
                        }
                        push(named_path);
                    }
                }
                if let Some(name) = &pick.name_bytes {
                    let path = if name.is_absolute() {
                        name.clone()
                    } else {
                        app.cwd.join(name)
                    };
                    let path = super::name::normalize(path);
                    if let Some(parent) = path.parent() {
                        push(parent.to_path_buf());
                    }
                    push(path);
                }
            }
        }
    }
    paths
}

/// The path a typed text names and what one `metadata` of it says: the typed branches
/// ask whether that path is a file, a folder, or neither, and asking separately
/// statted the same path two or three times in one pass.
pub(super) struct TypedStat {
    pub(super) path: PathBuf,
    pub(super) is_file: bool,
    pub(super) is_dir: bool,
}

/// The path `text` names in `cwd`, with its file- and folder-ness from one `metadata`.
pub(super) fn typed_stat(cwd: &Path, text: &str) -> TypedStat {
    let path = super::name::typed_path(cwd, text);
    let meta = crate::vfs::metadata(&path).ok();
    TypedStat {
        is_file: meta.as_ref().is_some_and(|meta| meta.is_file()),
        is_dir: meta.as_ref().is_some_and(|meta| meta.is_dir()),
        path,
    }
}

/// Whether `path` is a folder, from one `metadata`.
pub(super) fn path_is_dir(path: &Path) -> bool {
    crate::vfs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// Test-only stand-in for another process changing the disk while an answer is
/// being computed: `pick_answer` runs this between computing an answer from
/// its disk readings and storing those readings with it — the window a later
/// disk change must never be recorded into. It runs once, only in tests.
#[cfg(test)]
static AFTER_COMPUTE: std::sync::OnceLock<std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>> =
    std::sync::OnceLock::new();

#[cfg(test)]
pub(super) fn run_after_compute_hook() {
    let hook = AFTER_COMPUTE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap()
        .take();
    if let Some(hook) = hook {
        hook();
    }
}

/// Arms the compute-window hook above; see `run_after_compute_hook`.
#[cfg(test)]
pub(crate) fn set_after_compute_hook(hook: impl FnOnce() + Send + 'static) {
    *AFTER_COMPUTE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap() = Some(Box::new(hook));
}

impl App {
    /// The memo entry for the picker's state now, replacing any entry computed for
    /// another state. `None` when there is no picker.
    pub(super) fn pick_memo(&self) -> Option<std::cell::RefMut<'_, Option<PickMemo>>> {
        let pick = self.pick.as_ref()?;
        let mut memo = pick.memo.borrow_mut();
        if memo
            .as_ref()
            .is_none_or(|entry| !memo_matches(entry, self, pick))
        {
            *memo = Some(PickMemo::new(self, pick));
        }
        Some(memo)
    }

    /// Stamps `entry` with the disk state of `paths` now, replacing the state of a
    /// path already stamped: the reading just taken consulted the disk as it stands
    /// at the stamp, which is what `memo_matches` holds it to from here on.
    fn stamp_disk(&self, entry: &mut PickMemo, paths: &[PathBuf]) {
        for path in paths {
            let state = disk_state(path);
            if let Some(stamped) = entry.disk.iter_mut().find(|(seen, _, _)| seen == path) {
                *stamped = (path.clone(), state.0, state.1);
            } else {
                entry.disk.push((path.clone(), state.0, state.1));
            }
        }
    }

    /// Stamps `entry` with every path the answer now consulted the disk about.
    pub(super) fn stamp_answer_disk(&self, entry: &mut PickMemo) {
        let Some(pick) = &self.pick else {
            return;
        };
        let paths = answer_disk_paths(self, pick);
        self.stamp_disk(entry, &paths);
    }

    /// Stamps `entry` with the path the typed-folder reading consulted the disk about.
    fn stamp_typed_disk(&self, entry: &mut PickMemo) {
        let Some(pick) = &self.pick else {
            return;
        };
        if !pick.name.text.is_empty() {
            let paths = [super::name::typed_path(&self.cwd, &pick.name.text)];
            self.stamp_disk(entry, &paths);
        }
    }

    /// Whether the path the field names is a folder, from the memo when the state
    /// it was computed for still stands, and one `metadata` when it is not.
    pub(super) fn pick_typed_is_dir(&self) -> bool {
        if let Some(memo) = self.pick_memo()
            && let Some(is_dir) = memo.as_ref().and_then(|entry| entry.typed_dir)
        {
            return is_dir;
        }
        let Some(pick) = &self.pick else {
            return false;
        };
        let is_dir = typed_stat(&self.cwd, &pick.name.text).is_dir;
        if let Some(mut memo) = self.pick_memo()
            && let Some(entry) = memo.as_mut()
        {
            entry.typed_dir = Some(is_dir);
            self.stamp_typed_disk(entry);
        }
        is_dir
    }
}
