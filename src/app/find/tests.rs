//! Finder tests: landing a vanished build, and the supplement seen beside an index.

use super::{Finder, Found, Supplement, merge_found};
use crate::app::Entry;
use std::fs;
use std::path::PathBuf;

/// A build whose worker vanished (a panic on the pool drops its answer) is neither
/// pending nor landable. `land` clears the stuck `building` and marks the served
/// index stale, so the next search rebuilds instead of waiting on that root forever —
/// and a build still running is untouched.
#[test]
fn land_clears_a_building_whose_worker_vanished() {
    let root = PathBuf::from("/some/root");
    let mut finder = Finder {
        building: Some(root.clone()),
        ..Finder::default()
    };
    assert_eq!(finder.land(), None, "nothing landed");
    assert_eq!(
        finder.building, None,
        "the stuck build no longer blocks the root"
    );
    assert!(finder.stale, "the next find rebuilds behind the old index");
    assert!(!finder.is_building());

    // And a land with nothing in flight clears nothing and marks nothing.
    let mut idle = Finder::default();
    assert_eq!(idle.land(), None);
    assert!(!idle.stale);
}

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
    let supplement = Supplement::read(dir.path());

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

#[test]
fn a_supplement_is_dropped_with_its_index_and_kept_while_it_is_stale() {
    let root = PathBuf::from("/some/root");
    let supplement = Supplement {
        root: root.clone(),
        candidates: Vec::new(),
        truncated: false,
    };
    let mut finder = Finder {
        building: Some(root.clone()),
        supplement: Some(supplement),
        ..Finder::default()
    };

    finder.invalidate(&root);
    assert!(
        finder.supplement.is_some(),
        "the same folder keeps serving it stale, like the index beside it"
    );

    finder.invalidate(&PathBuf::from("/elsewhere"));
    assert!(
        finder.supplement.is_none(),
        "a different folder drops it with the index"
    );
}
