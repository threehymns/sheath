//! Recursive search below the folder on screen.
//!
//! Desktop: fff indexes on a debounced `Latest` worker and the supplement
//! enumerates on a second one beside it, tagged with its index generation,
//! so neither walk stalls a keystroke. Web: cached in-memory walk.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use super::Entry;
use super::scan::Found;

use rune::Waker;

#[cfg(not(target_arch = "wasm32"))]
use rune::Latest;

#[cfg(not(target_arch = "wasm32"))]
use fff_search::{
    FilePicker, FilePickerOptions, FileSearchConfig, FuzzySearchOptions, GitRecencyConfig,
    MixedItemRef, PaginationArgs, QueryParser,
};

mod supplement;

use self::supplement::Supplement;
#[cfg(not(target_arch = "wasm32"))]
use self::supplement::{Hit, TaggedSupplement, merge_hits};

/// The search below the folder on screen, and the index fff keeps for it.
pub(super) struct Finder {
    #[cfg(not(target_arch = "wasm32"))]
    index: Option<Index>,
    // The build in flight. `Latest` keeps the newest request only, so a walk
    // nobody waits for is dropped; builds wait out a 200ms quiet period first.
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Latest<Index>,
    // The supplement enumeration in flight, started beside every index build.
    #[cfg(not(target_arch = "wasm32"))]
    supplement_jobs: Latest<TaggedSupplement>,
    // The folder the build in flight covers (no duplicate walk for it).
    #[cfg(not(target_arch = "wasm32"))]
    building: Option<PathBuf>,
    // The served index no longer reflects the folder, so the next search asks
    // for a rebuild and keeps serving it until the new one lands.
    #[cfg(not(target_arch = "wasm32"))]
    stale: bool,
    // An invalidation landed mid-build, so `land` asks for one more behind it.
    #[cfg(not(target_arch = "wasm32"))]
    dirty: bool,
    // Paths fff never visits (hidden/ignored), enumerated once per generation
    // and following the index's lifecycle. On web: the whole search, cached
    // per folder and cleared by `invalidate` on a reload.
    supplement: Option<Supplement>,
    // Rows built for hits of the served index, by path: a keystroke that
    // re-finds a path clones its row instead of paying `Entry::at`'s stat
    // again. Cleared with its index generation (see `resolve_hit`).
    #[cfg(not(target_arch = "wasm32"))]
    hits: HashMap<PathBuf, Entry>,
    // Landed beside its index build, held until that index lands (generation-checked).
    #[cfg(not(target_arch = "wasm32"))]
    pending_supplement: Option<TaggedSupplement>,
    // The generation the served supplement was enumerated beside; it serves
    // only beside that generation's index.
    #[cfg(not(target_arch = "wasm32"))]
    supplement_generation: u64,
    // Bumped per build; pairs a supplement with the index generation beside it.
    #[cfg(not(target_arch = "wasm32"))]
    generation: u64,
}

impl Default for Finder {
    fn default() -> Self {
        Finder {
            #[cfg(not(target_arch = "wasm32"))]
            index: None,
            // Trailing debounce: `build` guards on `building`, so repeated
            // searches cannot push the wait back and starve the rebuild.
            #[cfg(not(target_arch = "wasm32"))]
            jobs: Latest::default().debounce(std::time::Duration::from_millis(200)),
            #[cfg(not(target_arch = "wasm32"))]
            supplement_jobs: Latest::default(),
            #[cfg(not(target_arch = "wasm32"))]
            building: None,
            #[cfg(not(target_arch = "wasm32"))]
            stale: false,
            #[cfg(not(target_arch = "wasm32"))]
            dirty: false,
            supplement: None,
            #[cfg(not(target_arch = "wasm32"))]
            hits: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            pending_supplement: None,
            #[cfg(not(target_arch = "wasm32"))]
            supplement_generation: 0,
            #[cfg(not(target_arch = "wasm32"))]
            generation: 0,
        }
    }
}

impl Finder {
    pub(super) fn set_waker(&mut self, waker: Waker) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.jobs.set_waker(waker.clone());
            self.supplement_jobs.set_waker(waker);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = waker;
    }

    /// Drops the cached hit rows without touching the served index or
    /// supplement: a watcher that opened after the folder was listed owes a
    /// reconcile read, deferred while a search shows, so rows cached across
    /// the opening gap are dropped here and the next find re-stats them.
    pub(super) fn clear_hits(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.hits.clear();
    }

    /// Marks the index for `root` stale, so the next search rebuilds it in the
    /// background while this one keeps being served. A different root drops
    /// everything at once.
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
                self.supplement_generation = 0;
                self.pending_supplement = None;
                self.hits.clear();
                self.jobs.cancel();
                self.supplement_jobs.cancel();
                return;
            }
            // The supplement is kept beside its index and cleared when the
            // rebuild lands clean; cached hit rows belong to the generation
            // being replaced, so they drop with the invalidation. Cancelling
            // both jobs forgets the root key `build` asked with
            // (`request_if_changed`), so the next search legitimately re-asks
            // for this folder instead of being deduped against the stale
            // generation; an answer still in flight is stale for the same
            // reason and is dropped with it.
            self.stale = true;
            self.hits.clear();
            self.jobs.cancel();
            self.supplement_jobs.cancel();
            if self.building.as_deref() == Some(root) {
                self.dirty = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = root;
            // The cached enumeration is the whole web search, so a reload
            // drops it: the next find re-enumerates the folder as it stands.
            self.supplement = None;
        }
    }

    /// Whether the folder is still being walked for the search (index or supplement).
    pub(super) fn is_building(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            (self.building.is_some() && self.jobs.is_pending()) || self.supplement_jobs.is_pending()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// The folder an index (or its supplement) that just finished covers, so
    /// the caller searches again over it.
    pub(super) fn land(&mut self) -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Supplement first: held pending beside a build still in flight,
            // promoted beside its served index. Neither crosses generations.
            let landed = match self.supplement_jobs.take() {
                Some(tagged) => self.land_supplement(tagged),
                None => None,
            };
            let Some(index) = self.jobs.take() else {
                // A build whose worker vanished is neither pending nor
                // landable: clear it and mark stale, so the next `find`
                // rebuilds instead of waiting.
                if !self.jobs.is_pending() && self.building.is_some() {
                    self.building = None;
                    self.stale = true;
                    // The build that `stale` replaces is gone (vanished, or
                    // cancelled by an invalidation that also set `dirty`):
                    // the next `find`'s build already postdates that
                    // invalidation, so no second walk behind a landing one is
                    // owed. Forgetting both keys lets that build ask again
                    // instead of being deduped against the lost generation.
                    self.dirty = false;
                    self.jobs.cancel();
                    self.supplement_jobs.cancel();
                }
                self.mark_supplement_missing();
                return landed;
            };
            self.building = None;
            let root = index.root.clone();
            let generation = index.generation;
            self.index = Some(index);
            self.hits.clear();
            self.stale = false;
            // The supplement enumerated beside this index promotes with it; a
            // pending one from another generation is dropped.
            let promoted = matches!(&self.pending_supplement,
                Some(p) if p.generation == generation && p.supplement.root == root);
            if promoted {
                let pending = self.pending_supplement.take().expect("promoted pending");
                self.supplement_generation = pending.generation;
                self.supplement = Some(pending.supplement);
            } else {
                self.pending_supplement = None;
            }
            if self.dirty {
                // Already behind the folder: serve this index stale (its
                // supplement beside it kept) while one more walk pair runs.
                // Forgetting both keys first keeps `build`'s
                // `request_if_changed` from deduping the owed walk against
                // the generation that just landed.
                self.dirty = false;
                self.stale = true;
                self.jobs.cancel();
                self.supplement_jobs.cancel();
                self.build(&root);
            } else if !promoted {
                // Clean land: the replaced generation's supplement drops.
                self.supplement = None;
                self.supplement_generation = 0;
            }
            self.mark_supplement_missing();
            Some(root)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// Takes a landed supplement: promotes it beside its served index, holds
    /// it pending while that index is still building, drops it for any other
    /// generation or root. Returns the root when it promoted.
    #[cfg(not(target_arch = "wasm32"))]
    fn land_supplement(&mut self, tagged: TaggedSupplement) -> Option<PathBuf> {
        let TaggedSupplement {
            supplement,
            generation,
        } = tagged;
        let served = matches!(&self.index, Some(index)
            if index.generation == generation && index.root == supplement.root);
        if self.building.is_none() && served {
            let root = supplement.root.clone();
            self.supplement = Some(supplement);
            self.supplement_generation = generation;
            return Some(root);
        }
        if self.building.as_deref() == Some(supplement.root.as_path()) {
            self.pending_supplement = Some(TaggedSupplement {
                supplement,
                generation,
            });
        }
        None
    }

    /// A supplement worker that vanished must not strand this generation
    /// ranked-only: mark stale so the next `find` rebuilds both.
    #[cfg(not(target_arch = "wasm32"))]
    fn mark_supplement_missing(&mut self) {
        let missing = !self.supplement_jobs.is_pending()
            && self.pending_supplement.is_none()
            && matches!(&self.index, Some(index)
                if index.generation != self.supplement_generation
                    || !matches!(&self.supplement, Some(s) if s.root == index.root));
        if missing {
            // The rebuild this asks for must not be deduped against the
            // generation whose supplement is missing, so forget both keys
            // here as `invalidate` does: neither job is pending (the check
            // above), so cancelling only drops the remembered roots.
            self.stale = true;
            self.jobs.cancel();
            self.supplement_jobs.cancel();
        }
    }

    /// Every entry under `root` matching `query`, best first. The first
    /// search in a folder starts the walk and returns empty; the caller
    /// searches again when [`land`](Finder::land) says it is ready.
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
            // `apply_filter` decides whether a row is shown; cached per folder.
            let cached = matches!(&self.supplement, Some(supplement) if supplement.root == root);
            if !cached {
                self.supplement = Some(Supplement::read(root));
            }
            match &self.supplement {
                Some(supplement) if supplement.root == root => {
                    let (hits, truncated) = supplement.matching(query, limit);
                    let entries = hits
                        .into_iter()
                        .filter_map(|hit| Entry::at(hit.path, hit.relative))
                        .collect();
                    Found { entries, truncated }
                }
                _ => Found::default(),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // The listing filters hidden/rule-hidden rows after this returns,
            // so hand it a pool four times the limit, not the first `limit`.
            let fetch = limit.saturating_mul(4);
            let same = matches!(&self.index, Some(index) if index.root == root);
            if !same {
                self.index = None;
                self.stale = false;
                self.dirty = false;
                self.supplement = None;
                self.supplement_generation = 0;
                self.hits.clear();
                if self.building.as_deref() != Some(root) {
                    // Abandoning the pending supplement's generation with its
                    // root; a build for `root` keeps its pending supplement.
                    self.pending_supplement = None;
                    self.building = None;
                    self.jobs.cancel();
                    self.supplement_jobs.cancel();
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
            // fff's walker skips hidden and ignored names, so the supplement
            // adds the ones it never visited. Both sides yield paths first:
            // dedupe (and the hidden filter, when hidden rows are off) runs
            // on paths, so `Entry::at` is paid only for survivors, once per
            // generation. An ignored (not hidden) name surfaces either way.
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
                if let Some(entry) = self.resolve_hit(hit) {
                    entries.push(entry);
                }
            }
            Found { entries, truncated }
        }
    }

    /// Starts the index walk and the supplement enumeration beside it on
    /// their workers: neither runs in a keystroke frame.
    #[cfg(not(target_arch = "wasm32"))]
    fn build(&mut self, root: &Path) {
        if self.building.as_deref() == Some(root) {
            return;
        }
        // A clean served index for this folder is work already had: asking
        // again would only advance the generation past an answer nothing
        // pairs with. Guarding here, before the generation moves, is what
        // makes a repeated same-folder ask a no-op rather than a deduped
        // request under a fresh generation. A stale or dirty index (each
        // set only where both jobs were cancelled, forgetting their keys)
        // falls through and is legitimately asked for again.
        if !self.stale && !self.dirty && matches!(&self.index, Some(index) if index.root == root) {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let folder = root.to_path_buf();
        self.building = Some(folder.clone());
        // Keyed on the root: a repeated ask for the folder already being
        // walked (or just walked, until an invalidation cancels and forgets
        // the key) starts no second walk and does not push the index job's
        // debounce back.
        self.jobs
            .request_if_changed(&folder, move |root| Index::read(root, generation));
        self.supplement_jobs
            .request_if_changed(&folder, move |root| {
                TaggedSupplement::read(&root, generation)
            });
    }

    /// The cached supplement's candidates named like `query`, matched in
    /// memory. While the enumeration is still landing the search serves
    /// ranked-only; the merge tolerates the absent supplement.
    #[cfg(not(target_arch = "wasm32"))]
    fn supplement_matches(&self, root: &Path, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        match &self.supplement {
            Some(supplement) if supplement.root == root => supplement.matching(query, limit),
            _ => (Vec::new(), false),
        }
    }

    /// The row for a surviving hit: cached clone, else statted once and
    /// cached. Rows freeze within a generation until invalidation drops the
    /// cache; re-validating per keystroke would defeat the saving.
    #[cfg(not(target_arch = "wasm32"))]
    fn resolve_hit(&mut self, hit: Hit) -> Option<Entry> {
        if let Some(entry) = self.hits.get(&hit.path) {
            return Some(entry.clone());
        }
        let entry = Entry::at(hit.path.clone(), hit.relative)?;
        self.hits.insert(hit.path, entry.clone());
        Some(entry)
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Index {
    root: PathBuf,
    // None when fff could not open the folder: nothing below it can be searched.
    picker: Option<FilePicker>,
    // The build generation that produced it; pairs its supplement (see `Finder`).
    generation: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Index {
    /// Walks `root` and keeps the index, on the worker and not in the frame
    /// that typed the query.
    fn read(root: PathBuf, generation: u64) -> Index {
        let picker = FilePicker::new(FilePickerOptions {
            base_path: root.to_string_lossy().into_owned(),
            // The app watches itself; reloads rebuild.
            watch: false,
            // Search anywhere, home folder and root included.
            enable_home_dir_scanning: true,
            enable_fs_root_scanning: true,
            // Symlinked subfolders are searchable, as on the web walk.
            follow_symlinks: true,
            // No recent-commit boost per rebuild (fff diffs ten commits); status stays, no off switch.
            git_recency: GitRecencyConfig {
                enabled: false,
                ..Default::default()
            },
            ..Default::default()
        })
        .ok()
        .and_then(|mut picker| picker.collect_files().ok().map(|_| picker));
        Index {
            root,
            picker,
            generation,
        }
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

#[cfg(all(test, target_arch = "wasm32"))]
mod wasm_tests {
    use super::{Finder, Supplement};
    use std::path::PathBuf;

    /// The web cache is the whole search, so a reload's `invalidate` drops
    /// it outright and the next find re-enumerates the folder.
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
