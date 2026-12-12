//! The supplement beside a search index: the paths below the folder that fff's walker
//! never visits (hidden and ignored names), enumerated on a worker beside the index
//! build, then matched in memory per keystroke. Only matches are read back into rows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::super::Entry;
use super::super::scan::Found;

/// One path the supplement enumerated below a folder.
type Candidate = super::super::scan::BelowEntry;

/// The supplement enumerated beside one index generation.
pub(super) struct Supplement {
    pub(super) root: PathBuf,
    pub(super) candidates: Vec<Candidate>,
    // The enumeration hit its cap, so candidates below it may be missing.
    pub(super) truncated: bool,
    // The build generation enumerated beside; promoted only beside that index.
    pub(super) generation: u64,
}

impl Supplement {
    pub(super) fn read(root: &Path, generation: u64) -> Supplement {
        let found = super::super::scan::enumerate_below(root);
        Supplement {
            root: root.to_path_buf(),
            candidates: found.entries,
            truncated: found.truncated,
            generation,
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

/// Adds the supplement's entries to the ranked search, by path, cut to `limit`.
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
    use super::super::super::scan::Found;
    use super::{Supplement, merge_found};
    use crate::app::Entry;
    use std::fs;
    use std::path::PathBuf;

    fn at(path: &str) -> Entry {
        let mut entry = Entry::fixture(path.rsplit('/').next().unwrap(), false);
        entry.path = PathBuf::from(path);
        entry
    }

    #[test]
    fn supplement_adds_only_the_paths_the_ranked_search_missed() {
        let ranked = Found {
            entries: vec![at("/r/notes.md"), at("/r/alpha/notes-old.md")],
            truncated: false,
        };
        let extra = Found {
            entries: vec![
                at("/r/notes.md"),
                at("/r/.hidden-notes.md"),
                at("/r/ignored.log"),
            ],
            truncated: false,
        };
        let merged = merge_found(ranked, extra, 10);
        let paths: Vec<String> = merged
            .entries
            .iter()
            .map(|entry| entry.path.display().to_string())
            .collect();
        assert_eq!(
            paths,
            [
                "/r/notes.md",
                "/r/alpha/notes-old.md",
                "/r/.hidden-notes.md",
                "/r/ignored.log"
            ],
            "ranked matches lead, the missed ones follow, and no path repeats"
        );
        assert!(!merged.truncated);
    }

    #[test]
    fn supplement_truncates_to_the_limit_and_says_so() {
        let ranked = Found {
            entries: vec![at("/r/a-notes.md")],
            truncated: false,
        };
        let extra = Found {
            entries: vec![at("/r/.b-notes.md"), at("/r/.c-notes.md")],
            truncated: false,
        };
        let merged = merge_found(ranked, extra, 2);
        assert_eq!(merged.entries.len(), 2);
        assert!(
            merged.truncated,
            "the cut drops matches, so the count is a floor"
        );
    }

    #[test]
    fn supplement_matches_its_cached_candidates_without_rewalking() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("alpha")).unwrap();
        fs::write(dir.path().join("alpha/.notes-hidden.md"), "x").unwrap();
        fs::write(dir.path().join("alpha/ignored-notes.log"), "x").unwrap();
        fs::write(dir.path().join("other.txt"), "x").unwrap();
        let supplement = Supplement::read(dir.path(), 0);

        // A file arriving after enumeration is not a candidate until the next generation
        // enumerates again: a query matches the cache, it never walks the tree.
        fs::write(dir.path().join("late-notes.md"), "x").unwrap();
        let found = supplement.matching("notes", 10);
        let names: Vec<&str> = found
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(
            names.contains(&".notes-hidden.md"),
            "a hidden candidate matches: {names:?}"
        );
        assert!(
            names.contains(&"ignored-notes.log"),
            "an ignored candidate matches: {names:?}"
        );
        assert!(
            !names.contains(&"late-notes.md"),
            "the cached set is matched, not re-walked: {names:?}"
        );
        assert!(
            found
                .entries
                .iter()
                .all(|entry| entry.relative.as_deref() == Some("alpha")),
            "matches below carry the folder they were found in"
        );
        assert!(!found.truncated);

        let capped = supplement.matching("notes", 1);
        assert_eq!(capped.entries.len(), 1);
        assert!(
            capped.truncated,
            "the cut drops matches, so the count is a floor"
        );
    }
}
