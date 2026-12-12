//! Recursive search below the folder on screen.
//!
//! Desktop: fff indexes the folder once on a `Latest` worker (behind a 200ms debounce,
//! so watcher churn collapses into one rebuild per pause) and scores matches cheaply in
//! frame; the supplement (hidden/ignored paths fff never visits) enumerates on a second
//! `Latest` worker beside it, tagged with the index generation it was enumerated beside,
//! so neither walk stalls a keystroke. Web: plain in-memory walk, enumerated once per
//! folder and cached, matched per keystroke.

use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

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

mod supplement;

use self::supplement::Supplement;
#[cfg(not(target_arch = "wasm32"))]
use self::supplement::{TaggedSupplement, merge_found};

/// The search below the folder on screen, and the index fff keeps for it.
pub(super) struct Finder {
    #[cfg(not(target_arch = "wasm32"))]
    index: Option<Index>,
    // The build in flight. `Latest` keeps the newest request only, so a walk nobody is waiting
    // for any more is dropped rather than run. Builds wait out a 200ms quiet period first, so
    // watcher churn collapses into one rebuild per pause instead of a full-tree walk per write.
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Latest<Index>,
    // The supplement enumeration in flight, started beside every index build.
    #[cfg(not(target_arch = "wasm32"))]
    supplement_jobs: Latest<TaggedSupplement>,
    // The folder the build in flight covers, so typing again in the same folder does not ask for
    // the same walk twice.
    #[cfg(not(target_arch = "wasm32"))]
    building: Option<PathBuf>,
    // The served index no longer reflects the folder, so the next search asks for a rebuild and
    // keeps serving it until the new one lands: a reload must not blank the matches on screen.
    #[cfg(not(target_arch = "wasm32"))]
    stale: bool,
    // An invalidation landed mid-build: that walk pair covered a changed folder, so `land` asks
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
    // Landed beside its index build, held until that index lands (generation-checked).
    #[cfg(not(target_arch = "wasm32"))]
    pending_supplement: Option<TaggedSupplement>,
    // The generation the served supplement was enumerated beside; it serves only beside
    // that generation's index.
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
            // Trailing debounce on the request itself: the walk starts only
            // after 200ms with no newer one. Repeated searches while a build
            // is in flight never re-request (`build` guards on `building`),
            // so they cannot push the wait back and starve the rebuild.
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
                self.supplement_generation = 0;
                self.pending_supplement = None;
                self.jobs.cancel();
                self.supplement_jobs.cancel();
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

    /// The folder an index (or its supplement) that just finished covers, so the caller
    /// searches again over it.
    pub(super) fn land(&mut self) -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Supplement first: one that landed beside the index build still in flight
            // is held pending until that index lands; one whose index is already served
            // promotes beside it. Neither ever pairs with another generation.
            let landed = match self.supplement_jobs.take() {
                Some(tagged) => self.land_supplement(tagged),
                None => None,
            };
            let Some(index) = self.jobs.take() else {
                // Nothing index-side to land. A build whose worker vanished (a pool
                // panic takes its answer) is neither pending nor landable: clear it
                // and mark stale, so the next `find` rebuilds instead of waiting.
                if !self.jobs.is_pending() && self.building.is_some() {
                    self.building = None;
                    self.stale = true;
                }
                self.mark_supplement_missing();
                return landed;
            };
            self.building = None;
            let root = index.root.clone();
            let generation = index.generation;
            self.index = Some(index);
            self.stale = false;
            // The supplement enumerated beside this index promotes with it; a pending
            // one from another generation is dropped, never paired across generations.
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
                // Already behind the folder: serve this index stale, supplement beside
                // it kept, while one more walk pair runs behind it.
                self.dirty = false;
                self.stale = true;
                self.build(&root);
            } else if !promoted {
                // Clean land: the replaced generation's supplement drops; this
                // generation's promotes when its enumeration lands.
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

    /// Takes a landed supplement: promotes it beside its served index, holds it pending
    /// while that index is still building, drops it for any other generation or root.
    /// Returns the root when it promoted (the caller searches again over it).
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

    /// A supplement worker that vanished (a panic settles its job with nothing) must not
    /// strand this generation ranked-only: mark stale so the next `find` rebuilds both.
    #[cfg(not(target_arch = "wasm32"))]
    fn mark_supplement_missing(&mut self) {
        let missing = !self.supplement_jobs.is_pending()
            && self.pending_supplement.is_none()
            && matches!(&self.index, Some(index)
                if index.generation != self.supplement_generation
                    || !matches!(&self.supplement, Some(s) if s.root == index.root));
        if missing {
            self.stale = true;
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
                self.supplement_generation = 0;
                if self.building.as_deref() != Some(root) {
                    // Abandoning the pending supplement's generation with its root; a
                    // build already in flight for `root` keeps its pending supplement.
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

    /// Starts the index walk and the supplement enumeration beside it on their workers:
    /// neither runs in a keystroke frame, and the supplement may land before, with, or
    /// after its index (see `land_supplement`).
    #[cfg(not(target_arch = "wasm32"))]
    fn build(&mut self, root: &Path) {
        if self.building.as_deref() == Some(root) {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let folder = root.to_path_buf();
        self.building = Some(folder.clone());
        self.jobs
            .request(folder.clone(), move |root| Index::read(root, generation));
        self.supplement_jobs.request(folder, move |root| {
            TaggedSupplement::read(&root, generation)
        });
    }

    /// The cached supplement's candidates named like `query`, matched in memory. While
    /// the enumeration is still landing the search serves ranked-only; the merge in
    /// `find` tolerates the absent supplement, and `truncated` then reflects the rank
    /// alone until the supplement promotes and the next search merges it in.
    #[cfg(not(target_arch = "wasm32"))]
    fn supplement_matches(&self, root: &Path, query: &str, limit: usize) -> Found {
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
    // The build generation that produced it; pairs its supplement (see `Finder`).
    generation: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Index {
    /// Walks `root` and keeps the index. This is the expensive half of a search, which is why it
    /// runs on the worker and not in the frame that typed the query.
    fn read(root: PathBuf, generation: u64) -> Index {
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
        Index {
            root,
            picker,
            generation,
        }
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
