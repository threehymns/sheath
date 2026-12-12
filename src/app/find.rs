//! Recursive search below the folder on screen.
//!
//! The desktop build gives the walk and the ranking to fff, which indexes the folder once and
//! scores every match. That index means walking the whole tree, so it is built on `Latest` like a
//! folder scan: the keystroke that asks for the first search returns at once, the walk runs on a
//! worker, and the frame that lands the index searches again. The query itself is cheap against a
//! ready index, so it stays in the frame. A browser tab has no filesystem to index, so the web
//! demo keeps the plain walk over its in-memory tree.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::scan::Found;

use rune::Waker;

#[cfg(not(target_arch = "wasm32"))]
use rune::Latest;

#[cfg(not(target_arch = "wasm32"))]
use super::Entry;

#[cfg(not(target_arch = "wasm32"))]
use fff_search::{
    FilePicker, FilePickerOptions, FileSearchConfig, FuzzySearchOptions, MixedItemRef,
    PaginationArgs, QueryParser,
};

/// The search below the folder on screen, and the index fff keeps for it.
#[derive(Default)]
pub(super) struct Finder {
    #[cfg(not(target_arch = "wasm32"))]
    index: Option<Index>,
    // The build in flight. `Latest` keeps the newest request only, so a walk nobody is waiting
    // for any more is dropped rather than run.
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
    // An invalidation landed while a build for the same folder was already running. That build
    // is not cancelled — it may be nearly done — but it walked a folder already changed, so
    // `land` asks for one more walk behind it.
    #[cfg(not(target_arch = "wasm32"))]
    dirty: bool,
    // The paths below the served index's folder that fff's walker never visits — hidden and
    // ignored names — enumerated once per index generation and matched in memory per keystroke.
    // It follows the index's lifecycle: a different folder drops it with the index, the same
    // folder keeps serving it while a reload rebuilds in the background, and the rebuild landing
    // clean clears it so the next search re-enumerates beside the new generation.
    #[cfg(not(target_arch = "wasm32"))]
    supplement: Option<Supplement>,
    // Rows built for hits of the served index, by path: a keystroke that re-finds a path
    // clones its row instead of paying `Entry::at`'s stat and rebuild for it again. It
    // follows the index's lifecycle like the supplement — cleared when the index is
    // invalidated or replaced, so a reload (the watcher's path here) re-reads the hits.
    #[cfg(not(target_arch = "wasm32"))]
    hits: HashMap<PathBuf, Entry>,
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
                self.hits.clear();
                self.jobs.cancel();
                return;
            }
            // The supplement is kept with the index it was enumerated beside and cleared when
            // the rebuild lands clean, so stale matches never mix generations.
            self.stale = true;
            // The cached hit rows are the index generation being replaced: drop them with
            // the invalidation, so the next search re-reads rather than cloning stale rows.
            self.hits.clear();
            if self.building.as_deref() == Some(root) {
                self.dirty = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = root;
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
                // Nothing to land. A build still running is simply not ready yet, but a
                // build whose worker vanished (a panic on the pool takes its answer with
                // it) is neither pending nor landable: clear it and mark the served index
                // stale, so the next `find` rebuilds instead of waiting on a walk that
                // will never land. Any old index stays served meanwhile.
                if !self.jobs.is_pending() && self.building.is_some() {
                    self.building = None;
                    self.stale = true;
                }
                return None;
            };
            self.building = None;
            let root = index.root.clone();
            self.index = Some(index);
            self.hits.clear();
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
            // The walk sees hidden names too; `apply_filter` decides whether a row is shown, so
            // a search and a plain folder listing hide the same rows.
            super::scan::search_below(root, query, limit)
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
                self.hits.clear();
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
            let (primary, primary_truncated) = index.search(query, fetch);
            // fff's walker skips hidden and ignored names, so the supplement adds the ones it
            // never visited. Both sides yield paths first: deduplication (and the hidden
            // filter, when hidden rows are off) runs on paths, so `Entry::at` — the stat —
            // is paid only for rows that survive into the result, once per index generation
            // (see `Finder::hits`). An ignored (but not hidden) name surfaces either way.
            let (extra, extra_truncated) = self.supplement_matches(root, query, fetch);
            let (hits, truncated) = merge_hits(
                primary,
                primary_truncated,
                extra,
                extra_truncated,
                fetch,
                show_hidden,
            );
            let mut entries = Vec::with_capacity(hits.len());
            for hit in hits {
                if let Some(entry) = self.hits.get(&hit.path) {
                    entries.push(entry.clone());
                } else if let Some(entry) = Entry::at(hit.path.clone(), hit.relative.clone()) {
                    self.hits.insert(hit.path.clone(), entry.clone());
                    entries.push(entry);
                }
            }
            Found { entries, truncated }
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

    /// The cached supplement's candidates named like `query`. Built lazily on first need beside
    /// a ready index, then matched in memory: one walk per index generation, not one per
    /// keystroke. While the index is stale its rebuild runs behind it, so the supplement
    /// enumerated beside it keeps being served; a missing one is enumerated only for a current
    /// index, never ahead of it.
    #[cfg(not(target_arch = "wasm32"))]
    fn supplement_matches(&mut self, root: &Path, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        let cached = matches!(&self.supplement, Some(supplement) if supplement.root == root);
        if !cached && !self.stale {
            self.supplement = Some(Supplement::read(root));
        }
        match &self.supplement {
            Some(supplement) if supplement.root == root => supplement.matching(query, limit),
            _ => (Vec::new(), false),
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

    fn search(&self, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        let Some(picker) = &self.picker else {
            return (Vec::new(), false);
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
        let mut hits = Vec::with_capacity(found.items.len());
        for item in found.items {
            let relative = match item {
                MixedItemRef::File(file) => file.relative_path(picker),
                MixedItemRef::Dir(dir) => dir.relative_path(picker),
            };
            // A folder comes with the separator that marks a search for folders only.
            let relative = relative.trim_end_matches(['/', '\\']).to_owned();
            let name = relative
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&relative)
                .to_owned();
            let folder = Path::new(&relative)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_string_lossy().into_owned());
            hits.push(Hit {
                path: self.root.join(&relative),
                name,
                relative: folder,
            });
        }
        (hits, truncated)
    }
}

/// One path a search found, with the name and folder it was found under, before any row is
/// built for it: merging and filtering run on these, and only a surviving path pays for
/// `Entry::at` (or its cached clone in `Finder::hits`).
#[cfg(not(target_arch = "wasm32"))]
struct Hit {
    path: PathBuf,
    name: String,
    relative: Option<String>,
}

/// One path the supplement enumerated below a folder, with the name and folder it was found
/// under, so a query matches it in memory and only a match becomes a candidate for a row.
#[cfg(not(target_arch = "wasm32"))]
struct Candidate {
    path: PathBuf,
    name: String,
    relative: Option<String>,
}

/// The paths below a folder that fff's walker never visits — hidden and ignored names —
/// enumerated once beside an index generation.
#[cfg(not(target_arch = "wasm32"))]
struct Supplement {
    root: PathBuf,
    candidates: Vec<Candidate>,
    // The enumeration hit its cap, so candidates below it may be missing.
    truncated: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Supplement {
    fn read(root: &Path) -> Supplement {
        let found = super::scan::enumerate_below(root);
        Supplement {
            root: root.to_path_buf(),
            candidates: found
                .entries
                .into_iter()
                .map(|entry| Candidate {
                    path: entry.path,
                    name: entry.name,
                    relative: entry.relative,
                })
                .collect(),
            truncated: found.truncated,
        }
    }

    /// The candidates named like `query`, up to `limit` paths, in enumeration order.
    fn matching(&self, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        let mut hits = Vec::new();
        let mut truncated = self.truncated;
        for candidate in &self.candidates {
            if !super::scan::contains_folded(&candidate.name, query) {
                continue;
            }
            if hits.len() >= limit {
                truncated = true;
                break;
            }
            hits.push(Hit {
                path: candidate.path.clone(),
                name: candidate.name.clone(),
                relative: candidate.relative.clone(),
            });
        }
        (hits, truncated)
    }
}

/// Whether a hit is hidden by its name or by a folder it was found under — the same rule
/// `Entry::hidden` applies to a built row, run on the path's strings so a hidden hit costs
/// no row at all when hidden rows are off.
#[cfg(not(target_arch = "wasm32"))]
fn hit_hidden(name: &str, relative: Option<&str>) -> bool {
    name.starts_with('.')
        || relative.is_some_and(|relative| {
            relative
                .split(['/', '\\'])
                .any(|part| part.starts_with('.') && part != "." && part != "..")
        })
}

/// Adds the supplement's paths to the ranked search, by path: the ranked order leads and the
/// supplement only contributes the paths the ranked search never visited. Duplicates and
/// (when hidden rows are off) hidden paths are dropped here, before any row is built for
/// them, and the survivors are cut to `limit`.
#[cfg(not(target_arch = "wasm32"))]
fn merge_hits(
    primary: Vec<Hit>,
    primary_truncated: bool,
    supplement: Vec<Hit>,
    supplement_truncated: bool,
    limit: usize,
    show_hidden: bool,
) -> (Vec<Hit>, bool) {
    let mut seen: HashSet<PathBuf> = HashSet::with_capacity(primary.len());
    let mut hits: Vec<Hit> = Vec::with_capacity(primary.len() + supplement.len());
    let mut truncated = primary_truncated || supplement_truncated;
    for hit in primary.into_iter().chain(supplement) {
        if !seen.insert(hit.path.clone()) {
            continue;
        }
        if !show_hidden && hit_hidden(&hit.name, hit.relative.as_deref()) {
            continue;
        }
        hits.push(hit);
    }
    if hits.len() > limit {
        truncated = true;
        hits.truncate(limit);
    }
    (hits, truncated)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
