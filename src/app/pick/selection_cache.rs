//! The picker's selection-derived mirror and answer, built once per selection state.
//!
//! On an ordinary poll and frame the rows' selection has not changed, so the mirror string and
//! the paths Accept would print are still the same. Building them walks every shown row and
//! clones every selected path; the footer only needs the count, and Accept only needs the vec
//! when the user takes the answer.

use super::{Mode, Pick};
use crate::app::App;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

/// The cache stored on `Pick`: `RefCell` because the footer reads it through `&App`.
#[derive(Default)]
pub(super) struct PickSelectionCache {
    inner: RefCell<Option<CachedSelection>>,
}

struct CachedSelection {
    key: PickSelectionKey,
    paths: Vec<PathBuf>,
    names: String,
}

#[derive(Clone, PartialEq, Eq)]
struct PickSelectionKey {
    listing_version: u64,
    selection_version: u64,
    cwd: PathBuf,
    mode: Mode,
    multiple: bool,
    filter: usize,
    filter_signature: u64,
}

impl App {
    fn pick_selection_key(&self, pick: &Pick) -> PickSelectionKey {
        let mut hasher = DefaultHasher::new();
        for filter in &pick.filters {
            filter.label.hash(&mut hasher);
            filter.globs.hash(&mut hasher);
        }
        PickSelectionKey {
            listing_version: self.listing.version(),
            selection_version: self.listing.selection_version(),
            cwd: self.cwd.clone(),
            mode: pick.mode,
            multiple: pick.multiple,
            filter: pick.filter,
            filter_signature: hasher.finish(),
        }
    }

    /// The selected paths and their comma-joined names, in display order: files passing the
    /// filter for an `open` request, or folders for a `folder` request that takes several.
    fn build_pick_selection(&self, pick: &Pick) -> (Vec<PathBuf>, String) {
        let folders = pick.mode == Mode::Folder;
        let mut paths = Vec::new();
        let mut names = String::new();
        for entry in self.listing.selected_rows() {
            let keep = if folders {
                entry.is_dir
            } else {
                !entry.is_dir && self.pick_matches(entry)
            };
            if !keep {
                continue;
            }
            paths.push(entry.path.clone());
            if let Some(name) = entry.path.file_name() {
                if !names.is_empty() {
                    names.push_str(", ");
                }
                names.push_str(&name.to_string_lossy());
            }
        }
        (paths, names)
    }

    fn with_pick_selection<T>(&self, pick: &Pick, read: impl FnOnce(&CachedSelection) -> T) -> T {
        let key = self.pick_selection_key(pick);
        if let Some(cached) = pick.selection_cache.inner.borrow().as_ref()
            && cached.key == key
        {
            return read(cached);
        }
        let (paths, names) = self.build_pick_selection(pick);
        let cached = CachedSelection { key, paths, names };
        let value = read(&cached);
        *pick.selection_cache.inner.borrow_mut() = Some(cached);
        value
    }

    /// The selected paths the cache holds for this picker's current mode.
    pub(super) fn pick_selection_paths(&self, pick: &Pick) -> Vec<PathBuf> {
        self.with_pick_selection(pick, |cached| cached.paths.clone())
    }

    /// The comma-joined names of the selected rows the cache holds. Only called for `open`, or
    /// for a `folder` request that accepts several.
    pub(super) fn pick_mirror_cached(&self, pick: &Pick) -> String {
        if pick.mode == Mode::Open && !pick.multiple {
            return self
                .selected_entry()
                .filter(|entry| !entry.is_dir && self.pick_matches(entry))
                .and_then(|entry| entry.path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        self.with_pick_selection(pick, |cached| cached.names.clone())
    }

    /// The fallback single-row mirror: an `open` or `folder` answer with no list names the one
    /// selected row when it fits the mode, and nothing when zero or several rows are chosen.
    pub(super) fn pick_single_mirror(&self, pick: &Pick) -> String {
        let mut selected = self.listing.selected_rows();
        let Some(entry) = selected.next() else {
            return String::new();
        };
        if selected.next().is_some() {
            return String::new();
        }
        let fits = match pick.mode {
            Mode::Open => true,
            Mode::Save => !entry.is_dir,
            Mode::Folder => entry.is_dir,
        };
        if fits {
            entry.name.clone()
        } else {
            String::new()
        }
    }

    /// The number of paths Accept would print right now. The footer reads this every frame;
    /// for an untyped multi-selection it comes from the cache without cloning paths.
    pub(crate) fn pick_answer_len(&self) -> usize {
        let Some(pick) = &self.pick else {
            return 0;
        };
        if !pick.typed_now() {
            match pick.mode {
                Mode::Open if pick.multiple => {
                    return self.with_pick_selection(pick, |cached| cached.paths.len());
                }
                Mode::Folder if pick.multiple => {
                    let folders = self.with_pick_selection(pick, |cached| cached.paths.len());
                    if folders > 0 {
                        return folders;
                    }
                }
                _ => {}
            }
        }
        self.pick_answer().len()
    }
}
