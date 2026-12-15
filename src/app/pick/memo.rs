//! The picker's memoized readings and the one-stat reading of a typed path: what a
//! frame recomputes least, and the stat the typed branches share.

use super::{Mode, Pick};
use crate::app::App;
use std::path::{Path, PathBuf};

/// The answer, mirror and typed-folder reading from one state of the picker, keyed on
/// everything they are computed from. A frame that changed none of these reuses the
/// entry; a folder change on disk arrives as a listing reload, which bumps the listing
/// version in the key. Readings fill lazily, each when first asked for.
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
        }
    }
}

/// Whether `memo` was computed for the state `app` and its picker stand in now.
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
        }
        is_dir
    }
}

/// Test-only stand-in for another process changing the disk while an answer is
/// being computed: `pick_answer` runs this between computing an answer and
/// storing it. It runs once, only in tests. (Throwaway base for PR #146 CI
/// pair: test support only, no fix.)
#[cfg(test)]
type AfterComputeHook = Option<Box<dyn FnOnce() + Send>>;

#[cfg(test)]
static AFTER_COMPUTE: std::sync::OnceLock<std::sync::Mutex<AfterComputeHook>> =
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
