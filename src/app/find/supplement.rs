//! The supplement beside a search index: the paths below the folder that fff's walker
//! never visits (hidden and ignored names), enumerated beside the index build on a
//! worker, then matched in memory per keystroke. Only matches are read back into rows.
//! On the web build the same enumeration is the whole search, cached per folder instead.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::super::Entry;
use super::super::scan::Found;

/// One path the supplement enumerated below a folder.
type Candidate = super::super::scan::BelowEntry;

/// The supplement enumerated beside one index generation. On the desktop build it is
/// tagged with that generation ([`TaggedSupplement`]) and serves only beside the index
/// it was enumerated with; on the web build it is cached per folder instead.
pub(super) struct Supplement {
    pub(super) root: PathBuf,
    pub(super) candidates: Vec<Candidate>,
    // The enumeration hit its cap, so candidates below it may be missing.
    pub(super) truncated: bool,
}

impl Supplement {
    pub(super) fn read(root: &Path) -> Supplement {
        let found = super::super::scan::enumerate_below(root);
        Supplement {
            root: root.to_path_buf(),
            candidates: found.entries,
            truncated: found.truncated,
        }
    }

    /// The candidates named like `query`, up to `limit` rows, in enumeration order.
    pub(super) fn matching(&self, query: &str, limit: usize) -> Found {
        let mut entries = Vec::new();
        let mut truncated = self.truncated;
        for candidate in &self.candidates {
            if !super::super::scan::contains_folded(&candidate.name, query) {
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

/// A supplement tagged with the build generation it was enumerated beside, so it can
/// promote and serve only beside that generation's index, never another.
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct TaggedSupplement {
    pub(super) supplement: Supplement,
    pub(super) generation: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl TaggedSupplement {
    pub(super) fn read(root: &Path, generation: u64) -> TaggedSupplement {
        TaggedSupplement {
            supplement: Supplement::read(root),
            generation,
        }
    }
}

/// Adds the supplement's entries to the ranked search, by path, cut to `limit`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn merge_found(primary: Found, supplement: Found, limit: usize) -> Found {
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
mod tests {
    use super::super::{Finder, Index};
    use super::{Supplement, TaggedSupplement};
    use std::path::PathBuf;

    #[test]
    fn a_landed_supplement_holds_for_its_index_and_never_crosses_generation() {
        let root = PathBuf::from("/some/root");
        let supplement = |generation: u64| TaggedSupplement {
            supplement: Supplement {
                root: root.clone(),
                candidates: Vec::new(),
                truncated: false,
            },
            generation,
        };
        let mut finder = Finder {
            building: Some(root.clone()),
            ..Finder::default()
        };
        // Beside the build still in flight: held pending, nothing served yet.
        assert_eq!(finder.land_supplement(supplement(1)), None);
        assert!(finder.pending_supplement.is_some());
        assert!(finder.supplement.is_none());
        // Its index lands (a real job, no picker): the pending supplement promotes.
        finder.jobs.request(root.clone(), move |root| Index {
            root,
            picker: None,
            generation: 1,
        });
        let mut landed = None;
        for _ in 0..5_000 {
            if let Some(root) = finder.land() {
                landed = Some(root);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(landed.as_deref(), Some(root.as_path()));
        assert_eq!(
            finder.supplement_generation, 1,
            "the supplement enumerated beside generation 1 serves beside it"
        );
        assert!(finder.supplement.is_some());
        // A later generation landing while generation 1 is served is dropped, and a
        // same-generation one promotes: supplements never cross generations.
        assert_eq!(finder.land_supplement(supplement(2)), None);
        assert_eq!(finder.supplement_generation, 1);
        assert_eq!(
            finder.land_supplement(supplement(1)).as_deref(),
            Some(root.as_path())
        );
        // A different root is dropped even while its build is in flight here.
        finder.building = Some(root.clone());
        let mut foreign = supplement(1);
        foreign.supplement.root = PathBuf::from("/elsewhere");
        assert_eq!(finder.land_supplement(foreign), None);
        assert!(finder.pending_supplement.is_none());
    }
}
