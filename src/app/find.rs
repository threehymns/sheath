//! Recursive search below the folder on screen.
//!
//! The desktop build gives the walk and the ranking to fff, which indexes the folder once and
//! scores every match. That index means walking the whole tree, so it is built on `Latest` like a
//! folder scan: the keystroke that asks for the first search returns at once, the walk runs on a
//! worker, and the frame that lands the index searches again. The query itself is cheap against a
//! ready index, so it stays in the frame. A browser tab has no filesystem to index, so the web
//! demo enumerates its in-memory tree once per folder and matches each keystroke against the
//! cached enumeration, like the desktop supplement does beside its index.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::scan::Found;

use rune::Waker;

#[cfg(not(target_arch = "wasm32"))]
use rune::Latest;

use super::Entry;

#[cfg(not(target_arch = "wasm32"))]
use fff_search::{
    FilePicker, FilePickerOptions, FileSearchConfig, FuzzySearchOptions, MixedItemRef,
    PaginationArgs, QueryParser,
};

/// The search below the folder on screen, and the index fff keeps for it.
pub(super) struct Finder {
    #[cfg(not(target_arch = "wasm32"))]
    index: Option<Index>,
    // The build in flight. `Latest` keeps the newest request only, so a walk nobody is waiting
    // for any more is dropped rather than run. Builds wait out a 200ms quiet period first, so
    // watcher churn collapses into one rebuild per pause instead of a full-tree walk per write.
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Latest<Index>,
    // The folder the build in flight covers, so typing again in the same folder does not ask for
    // the same walk twice.
    #[cfg(not(target_arch = "wasm32"))]
    building: Option<PathBuf>,
    // The served index no longer reflects the folder, so the next search asks for a rebuild and
    // keeps serving it until the new one lands: a reload must not blank the matches on screen.
    #[cfg(not(target_arch = "wasm32"))]
    stale: bool,
    // An invalidation landed mid-build: that walk covered a changed folder, so `land` asks
    // for one more behind it.
    #[cfg(not(target_arch = "wasm32"))]
    dirty: bool,
    // The paths below the served index's folder that fff's walker never visits — hidden and
    // ignored names — enumerated once per index generation and matched in memory per keystroke.
    // It follows the index's lifecycle: a different folder drops it with the index, the same
    // folder keeps serving it while a reload rebuilds in the background, and the rebuild landing
    // clean clears it so the next search re-enumerates beside the new generation. On the web
    // build there is no index beside it, so it is the whole search: enumerated on the first
    // find in a folder, matched per keystroke, and cleared by `invalidate` on a reload.
    supplement: Option<Supplement>,
}

impl Default for Finder {
    fn default() -> Self {
        Finder {
            #[cfg(not(target_arch = "wasm32"))]
            index: None,
            // Trailing debounce on the request itself: the walk starts only
            // after 200ms with no newer one. Repeated searches while a build
            // is in flight never re-request (`build` guards on `building`),
            // so they cannot push the wait back and starve the rebuild.
            #[cfg(not(target_arch = "wasm32"))]
            jobs: Latest::default().debounce(std::time::Duration::from_millis(200)),
            #[cfg(not(target_arch = "wasm32"))]
            building: None,
            #[cfg(not(target_arch = "wasm32"))]
            stale: false,
            #[cfg(not(target_arch = "wasm32"))]
            dirty: false,
            supplement: None,
        }
    }
}

impl Finder {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        #[cfg(not(target_arch = "wasm32"))]
        self.jobs.set_waker(waker);
        #[cfg(target_arch = "wasm32")]
        let _ = waker;
    }

    /// Marks the index for `root` stale, so the next search rebuilds it in the background while
    /// this one keeps being served. A different root drops everything at once.
    pub(super) fn invalidate(&mut self, root: &Path) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let same = self.index.as_ref().is_some_and(|index| index.root == root)
                || self.building.as_deref() == Some(root);
            if !same {
                self.index = None;
                self.building = None;
                self.stale = false;
                self.dirty = false;
                self.supplement = None;
                self.jobs.cancel();
                return;
            }
            // The supplement is kept with the index it was enumerated beside and cleared when
            // the rebuild lands clean, so stale matches never mix generations.
            self.stale = true;
            if self.building.as_deref() == Some(root) {
                self.dirty = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = root;
            // The cached enumeration is the whole web search, so a reload drops it: the next
            // find re-enumerates the folder as it now stands.
            self.supplement = None;
        }
    }

    /// Whether the folder is still being walked for the search.
    pub(super) fn is_building(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.building.is_some() && self.jobs.is_pending()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// The folder an index that just finished covers, so the caller searches again over it.
    pub(super) fn land(&mut self) -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(index) = self.jobs.take() else {
                // Nothing to land. A build whose worker vanished (a pool panic takes its
                // answer) is neither pending nor landable: clear it and mark the served
                // index stale, so the next `find` rebuilds instead of waiting forever.
                if !self.jobs.is_pending() && self.building.is_some() {
                    self.building = None;
                    self.stale = true;
                }
                return None;
            };
            self.building = None;
            let root = index.root.clone();
            self.index = Some(index);
            self.stale = false;
            if self.dirty {
                // Invalidated mid-build: the index just swapped in is already behind the
                // folder, so it is served stale while one more walk runs behind it. The
                // supplement stays with it until that walk lands clean.
                self.dirty = false;
                self.stale = true;
                self.build(&root);
            } else {
                // The rebuild landed clean: the supplement enumerated beside the replaced
                // index is dropped, so the next search re-enumerates beside the new one.
                self.supplement = None;
            }
            Some(root)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// Every entry under `root` that matches `query`, best matches first. The first search in a
    /// folder comes back empty and starts the walk instead; the caller searches again when
    /// [`land`](Finder::land) says the index is ready. A stale index for `root` is still served
    /// while its rebuild runs, so a reload never blanks the matches on screen.
    pub(super) fn find(
        &mut self,
        root: &Path,
        query: &str,
        limit: usize,
        show_hidden: bool,
    ) -> Found {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = show_hidden;
            // The enumeration sees hidden names too; `apply_filter` decides whether a row is
            // shown, so a search and a plain folder listing hide the same rows. It is cached
            // per folder and matched in memory per keystroke — one walk per folder (until a
            // reload invalidates it), not one per keystroke — beside the same 20,000-entry
            // cap the desktop supplement enumerates under, whose `truncated` it inherits.
            let cached = matches!(&self.supplement, Some(supplement) if supplement.root == root);
            if !cached {
                self.supplement = Some(Supplement::read(root));
            }
            match &self.supplement {
                Some(supplement) if supplement.root == root => supplement.matching(query, limit),
                _ => Found::default(),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // The listing filters hidden and rule-hidden rows out after this returns, so it is
            // handed a pool four times the limit: filtering the first `limit` ranks alone could
            // leave the list under-filled while unshown matches sat beyond the cut.
            let fetch = limit.saturating_mul(4);
            let same = matches!(&self.index, Some(index) if index.root == root);
            if !same {
                self.index = None;
                self.stale = false;
                self.dirty = false;
                self.supplement = None;
                if self.building.as_deref() != Some(root) {
                    self.building = None;
                    self.jobs.cancel();
                    self.build(root);
                }
                return Found::default();
            }
            if self.stale && self.building.is_none() {
                self.build(root);
            }
            let Some(index) = &self.index else {
                return Found::default();
            };
            let found = index.search(query, fetch);
            // fff's walker skips hidden and ignored names, so the supplement adds the ones it
            // never visited — unconditionally: the listing filters hidden rows out of what this
            // returns when hidden rows are off, exactly as it filters a plain listing, so an
            // ignored (but not hidden) name surfaces either way and a hidden one only when shown.
            let _ = show_hidden;
            let extra = self.supplement_matches(root, query, fetch);
            merge_found(found, extra, fetch)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn build(&mut self, root: &Path) {
        if self.building.as_deref() == Some(root) {
            return;
        }
        let folder = root.to_path_buf();
        self.building = Some(folder.clone());
        self.jobs.request(folder, Index::read);
    }

    /// The cached supplement's candidates named like `query`: built lazily beside a ready
    /// index, then matched in memory — one walk per index generation, not per keystroke. A
    /// missing supplement is enumerated only for a current index, never ahead of it.
    #[cfg(not(target_arch = "wasm32"))]
    fn supplement_matches(&mut self, root: &Path, query: &str, limit: usize) -> Found {
        let cached = matches!(&self.supplement, Some(supplement) if supplement.root == root);
        if !cached && !self.stale {
            self.supplement = Some(Supplement::read(root));
        }
        match &self.supplement {
            Some(supplement) if supplement.root == root => supplement.matching(query, limit),
            _ => Found::default(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Index {
    root: PathBuf,
    // None when fff could not open the folder: nothing below it can be searched.
    picker: Option<FilePicker>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Index {
    /// Walks `root` and keeps the index. This is the expensive half of a search, which is why it
    /// runs on the worker and not in the frame that typed the query.
    fn read(root: PathBuf) -> Index {
        let picker = FilePicker::new(FilePickerOptions {
            base_path: root.to_string_lossy().into_owned(),
            // The app has its own watcher, and a reload builds this index again.
            watch: false,
            // A file manager searches wherever the user is, home folder and root included.
            enable_home_dir_scanning: true,
            enable_fs_root_scanning: true,
            // A symlinked subfolder's contents are searchable, as they are on the web walk.
            follow_symlinks: true,
            ..Default::default()
        })
        .ok()
        .and_then(|mut picker| picker.collect_files().ok().map(|_| picker));
        Index { root, picker }
    }

    fn search(&self, query: &str, limit: usize) -> Found {
        let Some(picker) = &self.picker else {
            return Found::default();
        };
        let parsed = QueryParser::new(FileSearchConfig).parse(query);
        let found = picker.fuzzy_search_mixed(
            &parsed,
            None,
            FuzzySearchOptions {
                max_threads: 0,
                pagination: PaginationArgs { offset: 0, limit },
                ..Default::default()
            },
        );
        let truncated = found.total_matched > found.items.len();
        let mut entries = Vec::with_capacity(found.items.len());
        for item in found.items {
            let relative = match item {
                MixedItemRef::File(file) => file.relative_path(picker),
                MixedItemRef::Dir(dir) => dir.relative_path(picker),
            };
            // A folder comes with the separator that marks a search for folders only.
            let relative = relative.trim_end_matches(['/', '\\']).to_owned();
            let folder = Path::new(&relative)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_string_lossy().into_owned());
            if let Some(entry) = Entry::at(self.root.join(&relative), folder) {
                entries.push(entry);
            }
        }
        Found { entries, truncated }
    }
}

/// One path the supplement enumerated below a folder, with the name and folder it was found
/// under: a query matches it in memory and only a match is read back into a row.
type Candidate = super::scan::BelowEntry;

/// The paths below a folder that fff's walker never visits — hidden and ignored names —
/// enumerated once beside an index generation. On the web build the same enumeration is the
/// whole search, cached per folder instead.
struct Supplement {
    root: PathBuf,
    candidates: Vec<Candidate>,
    // The enumeration hit its cap, so candidates below it may be missing.
    truncated: bool,
}

impl Supplement {
    fn read(root: &Path) -> Supplement {
        let found = super::scan::enumerate_below(root);
        Supplement {
            root: root.to_path_buf(),
            candidates: found.entries,
            truncated: found.truncated,
        }
    }

    /// The candidates named like `query`, up to `limit` rows, in enumeration order.
    fn matching(&self, query: &str, limit: usize) -> Found {
        let mut entries = Vec::new();
        let mut truncated = self.truncated;
        for candidate in &self.candidates {
            if !super::scan::contains_folded(&candidate.name, query) {
                continue;
            }
            if entries.len() >= limit {
                truncated = true;
                break;
            }
            // A path the folder lost since enumeration has no row to give.
            if let Some(entry) = Entry::at(candidate.path.clone(), candidate.relative.clone()) {
                entries.push(entry);
            }
        }
        Found { entries, truncated }
    }
}

/// Adds the supplement's entries to the ranked search, by path, cut to `limit`.
#[cfg(not(target_arch = "wasm32"))]
fn merge_found(primary: Found, supplement: Found, limit: usize) -> Found {
    let mut seen: HashSet<PathBuf> = primary
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let mut entries = primary.entries;
    let mut truncated = primary.truncated || supplement.truncated;
    for entry in supplement.entries {
        if seen.insert(entry.path.clone()) {
            entries.push(entry);
        }
    }
    if entries.len() > limit {
        truncated = true;
        entries.truncate(limit);
    }
    Found { entries, truncated }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

#[cfg(all(test, target_arch = "wasm32"))]
mod wasm_tests {
    use super::{Finder, Supplement};
    use std::path::PathBuf;

    /// The web cache is the whole search, so a reload's `invalidate` drops it outright and
    /// the next find re-enumerates the folder.
    #[test]
    fn web_invalidate_clears_the_cached_enumeration() {
        let root = PathBuf::from("/home/you");
        let mut finder = Finder {
            supplement: Some(Supplement {
                root: root.clone(),
                candidates: Vec::new(),
                truncated: false,
            }),
            ..Finder::default()
        };
        finder.invalidate(&root);
        assert!(finder.supplement.is_none(), "the reload dropped the cache");
    }
}
