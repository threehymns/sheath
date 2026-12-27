//! The picker's memoized readings and the one-stat reading of a typed path: what a
//! frame recomputes least, the stat the typed branches share, and the `.`/`..`
//! resolution both are built on.

use super::cli::expand;
use super::{Mode, Pick};
use crate::app::App;
use std::path::{Component, Path, PathBuf};

/// The answer, mirror and typed-folder reading from one state of the picker, keyed on
/// everything they are computed from. A frame that changed none of these reuses the
/// entry; a folder change on disk arrives as a listing reload, which bumps the listing
/// version in the key. A reading taken from the disk stores the observations that
/// produced it (see `DiskObs`), so a path created, deleted or replaced since — or a
/// link retargeted under a `..` step — stays out of the entry even when no key field
/// changed: a path outside the listed folder never reloads it.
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
    /// The disk observations the stored readings were computed from.
    /// `memo_matches` holds them against the disk now — one stat per path a
    /// reading actually depended on, none for a reading the rows alone gave.
    pub(super) disk: Vec<DiskObs>,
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

/// One disk observation a memoized reading was computed from: the file- and
/// folder-ness one `metadata` of `path` saw at compute time. The observation is
/// carried out of the computation that made it, never re-read afterward, so a
/// disk change landing between computing and storing invalidates the reading
/// instead of becoming its baseline.
///
/// `via` is the path before normalization when that path has a `..` step: the
/// resolved `path` then depends on what a step out of a link resolves through,
/// so validation re-normalizes `via` and holds the result to it. Without a
/// `..` step normalization is lexical and the resolved path needs no such
/// check, which keeps typed readings without one at their one stat per hit.
pub(super) struct DiskObs {
    pub(super) path: PathBuf,
    pub(super) is_file: bool,
    pub(super) is_dir: bool,
    pub(super) via: Option<PathBuf>,
}

impl DiskObs {
    /// The observation `stat` already made while computing its reading.
    pub(super) fn from_stat(stat: &TypedStat) -> DiskObs {
        DiskObs {
            path: stat.path.clone(),
            is_file: stat.is_file,
            is_dir: stat.is_dir,
            via: stat.via.clone(),
        }
    }

    /// The observation of `path` made now, while its reading is computed.
    pub(super) fn observe(path: &Path, via: Option<PathBuf>) -> DiskObs {
        let (is_file, is_dir) = disk_state(path);
        DiskObs {
            path: path.to_path_buf(),
            is_file,
            is_dir,
            via,
        }
    }
}

/// Records `obs` with the readings it was computed for, unless an identical
/// observation is already recorded. Observations of one path that disagree are
/// all kept: together they match no single disk state, so `memo_matches`
/// rejects the entry instead of letting the first reading stand in for an
/// answer a later, different reading produced — a Save that statted one path
/// twice and saw it appear between the stats memoizes the empty answer under
/// neither reading alone, so the next read computes it afresh.
pub(super) fn record_disk(disk: &mut Vec<DiskObs>, obs: DiskObs) {
    if !disk.iter().any(|seen| {
        seen.path == obs.path
            && seen.is_file == obs.is_file
            && seen.is_dir == obs.is_dir
            && seen.via == obs.via
    }) {
        disk.push(obs);
    }
}

/// Records the observation `stat` already made while computing its reading.
pub(super) fn record_stat(disk: &mut Vec<DiskObs>, stat: &TypedStat) {
    record_disk(disk, DiskObs::from_stat(stat));
}

/// Observes `path` now, while its reading is computed, records that
/// observation, and answers whether the path is a folder.
pub(super) fn record_observe(disk: &mut Vec<DiskObs>, path: &Path, via: Option<PathBuf>) -> bool {
    let obs = DiskObs::observe(path, via);
    let is_dir = obs.is_dir;
    record_disk(disk, obs);
    is_dir
}

/// Observes `parent` now and records it; see `record_observe`.
pub(super) fn record_parent(disk: &mut Vec<DiskObs>, parent: &Path) -> bool {
    record_observe(disk, parent, None)
}

/// The path `text` names in `cwd` before normalization, when it has a `..`
/// step, and the normalized path it resolves to: see `DiskObs::via`.
pub(super) fn typed_path_via(cwd: &Path, text: &str) -> (PathBuf, Option<PathBuf>) {
    let path = expand(text);
    let path = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    let via = normalize_via(&path);
    (normalize(path), via)
}

/// `path` itself when it has a `..` step, else `None`: only such a path
/// resolves differently as the folders under it change.
pub(super) fn normalize_via(path: &Path) -> Option<PathBuf> {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
        .then(|| path.to_path_buf())
}

/// The file- and folder-ness one `metadata` of `path` sees now: the reading a
/// computation observes, and the state a stored observation is held against.
pub(super) fn disk_state(path: &Path) -> (bool, bool) {
    let meta = crate::vfs::metadata(path).ok();
    (
        meta.as_ref().is_some_and(|meta| meta.is_file()),
        meta.as_ref().is_some_and(|meta| meta.is_dir()),
    )
}

/// Whether `memo` was computed for the state `app` and its picker stand in now,
/// disk included: every observed path must still be the file or folder it was
/// when the reading that consulted it was taken, and a path reached through a
/// `..` step must still resolve the same way.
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
        && memo.disk.iter().all(|obs| {
            disk_state(&obs.path) == (obs.is_file, obs.is_dir)
                && obs
                    .via
                    .as_ref()
                    .is_none_or(|pre| normalize(pre.clone()) == obs.path)
        })
}

/// The path a typed text names and what one `metadata` of it says: the typed branches
/// ask whether that path is a file, a folder, or neither, and asking separately
/// statted the same path two or three times in one pass. `via` is the path before
/// normalization when it has a `..` step; see `DiskObs`.
pub(super) struct TypedStat {
    pub(super) path: PathBuf,
    pub(super) is_file: bool,
    pub(super) is_dir: bool,
    pub(super) via: Option<PathBuf>,
}

/// The path `text` names in `cwd`, with its file- and folder-ness from one `metadata`.
pub(super) fn typed_stat(cwd: &Path, text: &str) -> TypedStat {
    let (path, via) = typed_path_via(cwd, text);
    let meta = crate::vfs::metadata(&path).ok();
    TypedStat {
        is_file: meta.as_ref().is_some_and(|meta| meta.is_file()),
        is_dir: meta.as_ref().is_some_and(|meta| meta.is_dir()),
        path,
        via,
    }
}

/// Test-only stand-in for another process changing the disk while an answer is
/// being computed: `pick_answer` runs this between computing an answer from
/// its disk readings and storing those readings with it — the window a later
/// disk change must never be recorded into. It runs once, only in tests, and
/// only on the thread that armed it: the slot is thread-local, so a parallel
/// test computing its own answer on its own thread cannot consume another
/// test's hook, and a hook armed but never run dies with its test thread
/// instead of leaking into a later test.
#[cfg(test)]
type AfterComputeHook = Option<Box<dyn FnOnce() + Send>>;

#[cfg(test)]
thread_local! {
    static AFTER_COMPUTE: std::cell::RefCell<AfterComputeHook> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn run_after_compute_hook() {
    let hook = AFTER_COMPUTE.with(|hook| hook.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

/// Arms the compute-window hook above on this thread; see `run_after_compute_hook`.
#[cfg(test)]
pub(crate) fn set_after_compute_hook(hook: impl FnOnce() + Send + 'static) {
    AFTER_COMPUTE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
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

    /// Whether the path the field names is a folder, from the memo when the state
    /// it was computed for still stands, and one `metadata` when it is not. The
    /// observation stored with the reading is the one that computed it.
    pub(super) fn pick_typed_is_dir(&self) -> bool {
        if let Some(memo) = self.pick_memo()
            && let Some(is_dir) = memo.as_ref().and_then(|entry| entry.typed_dir)
        {
            return is_dir;
        }
        let Some(pick) = &self.pick else {
            return false;
        };
        let stat = typed_stat(&self.cwd, &pick.name.text);
        let is_dir = stat.is_dir;
        if let Some(mut memo) = self.pick_memo()
            && let Some(entry) = memo.as_mut()
        {
            entry.typed_dir = Some(is_dir);
            record_stat(&mut entry.disk, &stat);
        }
        is_dir
    }
}

/// Whether Win32 would read a name as a different one: only the verbatim form keeps a name
/// that ends in a dot or a space.
#[cfg(any(windows, test))]
fn ends_in_dot_or_space(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes()
        .last()
        .is_some_and(|byte| *byte == b'.' || *byte == b' ')
}

/// The plain spelling of a verbatim UNC root. Server and share go into one path, because a
/// path that holds only the root separator would lose them to the root component that follows.
#[cfg(any(windows, test))]
fn unc_root(server: &std::ffi::OsStr, share: &std::ffi::OsStr) -> std::ffi::OsString {
    let mut root = std::ffi::OsString::from("\\\\");
    root.push(server);
    root.push("\\");
    root.push(share);
    root
}

/// A resolved path as the picker shows it. `canonicalize` answers a verbatim `\\?\…` path on
/// Windows, while the dialog and its caller both want the ordinary spelling. A name that ends
/// in a dot or a space keeps the verbatim form, because plain Win32 would read it as another
/// name.
#[cfg(not(target_arch = "wasm32"))]
fn plain_path(path: PathBuf) -> PathBuf {
    #[cfg(not(windows))]
    {
        path
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};

        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return path;
        };
        let kind = prefix.kind();
        let unnamed = match &kind {
            Prefix::VerbatimUNC(server, share) => {
                ends_in_dot_or_space(server) || ends_in_dot_or_space(share)
            }
            _ => false,
        };
        if unnamed
            || components
                .clone()
                .any(|part| ends_in_dot_or_space(part.as_os_str()))
        {
            return path;
        }
        let mut plain = PathBuf::new();
        match kind {
            Prefix::VerbatimDisk(disk) => plain.push(format!("{}:", disk as char)),
            Prefix::VerbatimUNC(server, share) => plain.push(unc_root(server, share)),
            _ => return path,
        }
        for component in components {
            plain.push(component.as_os_str());
        }
        plain
    }
}

/// A path with its `.` and `..` steps resolved. A `..` out of a link names the folder the link
/// points at, not the folder that holds it, so that one step is resolved through the filesystem;
/// every other step is lexical, so a name that is not there yet still resolves as the path it
/// spells.
pub(super) fn normalize(path: PathBuf) -> PathBuf {
    let absolute = path.is_absolute();
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // Resolve the step through the filesystem when the component walked out of is a
                // link. A name that is not there yet, or a plain folder, pops lexically, which
                // keeps ordinary `.` and `..` navigation working for a path that does not
                // exist. The browser build has no links in its demo tree, so it stays lexical.
                #[cfg(not(target_arch = "wasm32"))]
                if let Ok(meta) = crate::vfs::symlink_metadata(&out)
                    && meta.file_type().is_symlink()
                    && let Ok(target) = crate::vfs::canonicalize(&out)
                {
                    out = plain_path(target);
                }
                let popped = out.pop();
                if !popped && !absolute {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{DiskObs, PickMemo, ends_in_dot_or_space, record_disk, unc_root};

    #[test]
    fn a_name_that_ends_in_a_dot_or_a_space_needs_the_verbatim_form() {
        use std::ffi::OsStr;

        assert!(ends_in_dot_or_space(OsStr::new("name.")));
        assert!(ends_in_dot_or_space(OsStr::new("name ")));
        assert!(!ends_in_dot_or_space(OsStr::new("name")));
        assert!(!ends_in_dot_or_space(OsStr::new("")));
    }

    // A Save stats the typed path, then the slash-stripped name again: when
    // the two stats disagree (the folder appeared between them), the empty
    // answer the second stat produced must not be stored under the first
    // reading alone, or `memo_matches` would keep serving it once the folder
    // is gone again. The memo is seeded with the two readings `record_disk`
    // was asked to keep, and the folder is gone, so only keeping both makes
    // the next read compute the save name instead of the stale empty answer.
    #[test]
    fn conflicting_stats_for_one_path_cannot_leave_a_stale_empty_save_answer() {
        use crate::app::pick::{Mode, Pick, Request};

        let dir = tempfile::tempdir().unwrap();
        let report = dir.path().join("B").join("report");
        std::fs::create_dir(report.parent().unwrap()).unwrap();
        let mut app = crate::app::App::open_with(
            dir.path().to_path_buf(),
            crate::settings::Settings::default(),
        );
        app.settle_scan();
        app.pick = Some(Pick::new(&Request {
            mode: Mode::Save,
            multiple: false,
            print0: false,
            name: String::new(),
            name_bytes: None,
            filters: Vec::new(),
            filter_current: None,
            filter_out: None,
            accept_label: None,
            start: None,
            title: None,
            parent_window: None,
            choices: Vec::new(),
            modal: true,
        }));
        app.pick_name().text = format!("{}/", report.display());
        app.pick_name().mark_edited();

        let mut entry = PickMemo::new(&app, app.pick.as_ref().unwrap());
        entry.answer = Some(Vec::new());
        let missing = || DiskObs {
            path: report.clone(),
            is_file: false,
            is_dir: false,
            via: None,
        };
        record_disk(&mut entry.disk, missing());
        record_disk(&mut entry.disk, missing());
        record_disk(
            &mut entry.disk,
            DiskObs {
                path: report.clone(),
                is_file: false,
                is_dir: true,
                via: None,
            },
        );
        assert_eq!(
            entry.disk.len(),
            2,
            "an identical duplicate collapses, a conflicting reading is kept"
        );
        *app.pick.as_ref().unwrap().memo.borrow_mut() = Some(entry);
        assert_eq!(
            app.pick_answer(),
            [report],
            "no disk state matches both readings, so the stale empty answer \
             is not reused and the save name answers again"
        );
    }

    #[test]
    fn a_verbatim_unc_root_loses_only_its_verbatim_prefix() {
        use std::ffi::OsStr;

        assert_eq!(
            unc_root(OsStr::new("server"), OsStr::new("share")),
            OsStr::new("\\\\server\\share")
        );
    }
}
