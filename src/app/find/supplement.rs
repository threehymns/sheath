//! The supplement beside a search index: the paths below the folder that fff's walker
//! never visits (hidden and ignored names), enumerated beside the index build on a
//! worker, then matched in memory per keystroke. Matches stay paths until the merge
//! has deduped and filtered them; only survivors are read back into rows. On the web
//! build the same enumeration is the whole search, cached per folder instead.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One path the supplement enumerated below a folder.
type Candidate = super::super::scan::BelowEntry;

/// One path a search found, with the name and folder it was found under, before any
/// row is built for it: merging and filtering run on these, and only a surviving
/// path pays for `Entry::at` (or its cached clone in `Finder`'s hit cache). The
/// name is read by the desktop merge's hidden filter; web resolves from the path.
#[allow(dead_code)]
pub(super) struct Hit {
    pub(super) path: PathBuf,
    pub(super) name: String,
    pub(super) relative: Option<String>,
}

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

    /// The candidates named like `query`, up to `limit` paths, in enumeration order.
    pub(super) fn matching(&self, query: &str, limit: usize) -> (Vec<Hit>, bool) {
        let mut hits = Vec::new();
        let mut truncated = self.truncated;
        for candidate in &self.candidates {
            if !super::super::scan::contains_folded(&candidate.name, query) {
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

/// Whether a hit is hidden by its name or by a folder it was found under — the same
/// rule `Entry::hidden` applies to a built row, run on the path's strings so a hidden
/// hit costs no row at all when hidden rows are off.
#[cfg(not(target_arch = "wasm32"))]
fn hit_hidden(name: &str, relative: Option<&str>) -> bool {
    name.starts_with('.')
        || relative.is_some_and(|relative| {
            relative
                .split(|ch| ch == '/' || (cfg!(windows) && ch == '\\'))
                .any(|part| part.starts_with('.') && part != "." && part != "..")
        })
}

/// Adds the supplement's paths to the ranked search, by path: the ranked order leads
/// and the supplement only contributes the paths the ranked search never visited.
/// Duplicates and (when hidden rows are off) hidden paths are dropped here, before
/// any row is built for them, and the walk stops once `limit` survivors are in:
/// neither statistics nor result slots are spent on hits that will not show, and
/// neither are the hash inserts for the hits past the cut.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn merge_hits(
    primary: Vec<Hit>,
    primary_truncated: bool,
    supplement: Vec<Hit>,
    supplement_truncated: bool,
    limit: usize,
    show_hidden: bool,
) -> (Vec<Hit>, bool) {
    let mut seen: HashSet<PathBuf> = HashSet::with_capacity(primary.len());
    let mut hits: Vec<Hit> = Vec::with_capacity((primary.len() + supplement.len()).min(limit));
    let mut truncated = primary_truncated || supplement_truncated;
    for hit in primary.into_iter().chain(supplement) {
        if hits.len() >= limit {
            // At the limit the survivors are settled. An input pool that was
            // itself cut already says so (`truncated`), so stop without
            // walking the rest; otherwise only a further survivor proves the
            // count is a floor, so probe until the first one.
            if truncated
                || !(seen.contains(&hit.path)
                    || (!show_hidden && hit_hidden(&hit.name, hit.relative.as_deref())))
            {
                truncated = true;
                break;
            }
            continue;
        }
        if !seen.insert(hit.path.clone()) {
            continue;
        }
        if !show_hidden && hit_hidden(&hit.name, hit.relative.as_deref()) {
            continue;
        }
        hits.push(hit);
    }
    (hits, truncated)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::{Finder, Index};
    use super::{Supplement, TaggedSupplement, hit_hidden};
    use std::path::PathBuf;

    #[test]
    fn a_backslash_in_a_folder_name_is_a_separator_only_on_windows() {
        assert_eq!(
            hit_hidden("notes.md", Some("a\\.b")),
            cfg!(windows),
            "on Unix a backslash is part of the folder's name, not a separator"
        );
        assert!(hit_hidden("notes.md", Some(".secret")));
        assert!(hit_hidden(".notes.md", None));
    }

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
