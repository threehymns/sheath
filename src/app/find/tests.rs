//! Finder tests: landing a vanished build, the supplement beside an index,
//! and the hit-row cache's lifecycle.

use super::{Finder, Hit, Index, Memo, Supplement, merge_hits};
use crate::app::Entry;
use crate::app::scan::Found;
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

fn hit(path: &str) -> Hit {
    Hit {
        path: PathBuf::from(path),
        name: path.rsplit('/').next().unwrap().to_owned(),
        relative: None,
    }
}

#[test]
fn supplement_adds_only_the_paths_the_ranked_search_missed() {
    let ranked = vec![hit("/r/notes.md"), hit("/r/alpha/notes-old.md")];
    let extra = vec![
        hit("/r/notes.md"),
        hit("/r/.hidden-notes.md"),
        hit("/r/ignored.log"),
    ];
    let (merged, truncated) = merge_hits(ranked, false, extra, false, 10, true);
    let paths: Vec<String> = merged
        .iter()
        .map(|hit| hit.path.display().to_string())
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
    assert!(!truncated);
}

#[test]
fn supplement_truncates_to_the_limit_and_says_so() {
    let ranked = vec![hit("/r/a-notes.md")];
    let extra = vec![hit("/r/.b-notes.md"), hit("/r/.c-notes.md")];
    let (merged, truncated) = merge_hits(ranked, false, extra, false, 2, true);
    assert_eq!(merged.len(), 2);
    assert!(truncated, "the cut drops matches, so the count is a floor");
}

#[test]
fn a_merge_that_exactly_fills_the_limit_is_not_truncated_by_trailing_duplicates() {
    let ranked = vec![hit("/r/a-notes.md"), hit("/r/b-notes.md")];
    let extra = vec![hit("/r/a-notes.md")];
    let (merged, truncated) = merge_hits(ranked, false, extra, false, 2, true);
    assert_eq!(merged.len(), 2);
    assert!(
        !truncated,
        "the trailing duplicate is no further survivor, so the count is exact"
    );
}

#[test]
fn hidden_paths_are_dropped_before_any_row_when_hidden_rows_are_off() {
    let ranked = vec![
        hit("/r/notes.md"),
        hit("/r/.notes-hidden.md"),
        Hit {
            path: PathBuf::from("/r/.secret/notes.md"),
            name: "notes.md".to_owned(),
            relative: Some(".secret".to_owned()),
        },
    ];
    let (merged, _) = merge_hits(ranked, false, Vec::new(), false, 10, false);
    let names: Vec<&str> = merged.iter().map(|hit| hit.name.as_str()).collect();
    assert_eq!(
        names,
        ["notes.md"],
        "only the visible hit survives: {names:?}"
    );

    let (shown, _) = merge_hits(
        vec![
            hit("/r/notes.md"),
            Hit {
                path: PathBuf::from("/r/.secret/notes.md"),
                name: "notes.md".to_owned(),
                relative: Some(".secret".to_owned()),
            },
        ],
        false,
        Vec::new(),
        false,
        10,
        true,
    );
    assert_eq!(shown.len(), 2, "shown hidden rows keep every hit");
}

#[test]
fn cached_hit_rows_survive_a_same_root_invalidation_until_the_rebuild_lands() {
    let root = PathBuf::from("/some/root");
    let mut finder = Finder {
        building: Some(root.clone()),
        hits: std::collections::HashMap::from([(
            PathBuf::from("/some/root/notes.md"),
            Entry::fixture("notes.md", false),
        )]),
        ..Finder::default()
    };

    finder.invalidate(&root);
    assert!(
        !finder.hits.is_empty(),
        "the same folder keeps serving the stale rows beside its stale index: \
         they drop once, when the rebuild lands"
    );

    finder.clear_hits();
    assert!(finder.hits.is_empty(), "clear_hits drops the cached rows");

    finder.hits.insert(
        PathBuf::from("/some/root/notes.md"),
        Entry::fixture("notes.md", false),
    );
    finder.invalidate(&PathBuf::from("/elsewhere"));
    assert!(
        finder.hits.is_empty(),
        "a different folder drops them with the index"
    );
}

#[test]
fn a_memoized_search_answers_until_invalidation_drops_it() {
    let root = PathBuf::from("/some/root");
    let mut finder = Finder {
        index: Some(Index {
            root: root.clone(),
            picker: None,
            generation: 1,
        }),
        memo: Some(Memo {
            root: root.clone(),
            query: "notes".to_owned(),
            show_hidden: true,
            limit: 10,
            generation: 1,
            supplement_generation: 0,
            found: Found {
                entries: vec![Entry::fixture("notes.md", false)],
                truncated: false,
            },
        }),
        ..Finder::default()
    };

    // A picker-less index finds nothing on its own, so the row below can only
    // be the memo answering the same search over the same generations.
    let found = finder.find(&root, "notes", 10, true);
    let names: Vec<&str> = found
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["notes.md"], "the memo serves the rows it stored");

    finder.invalidate(&root);
    assert!(
        finder.memo.is_none(),
        "a same-root invalidation drops the memo, even though the stale \
         index and its hit rows keep serving"
    );
    let found = finder.find(&root, "notes", 10, true);
    assert!(
        found.entries.is_empty(),
        "without the memo the search recomputes over the stale index"
    );
}

#[test]
fn the_hit_cache_clears_at_the_cap_instead_of_growing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.md");
    fs::write(&file, "x").unwrap();
    let cap = super::super::scan::SUPPLEMENT_LIMIT;
    let mut finder = Finder {
        hits: (0..cap)
            .map(|i| (PathBuf::from(format!("p{i}")), Entry::fixture("x", false)))
            .collect(),
        ..Finder::default()
    };
    let entry = finder
        .resolve_hit(Hit {
            path: file,
            name: "notes.md".to_owned(),
            relative: None,
        })
        .expect("the row stats");
    assert_eq!(entry.name, "notes.md");
    assert_eq!(
        finder.hits.len(),
        1,
        "past the cap the cache cleared and took only the new row"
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
    let (found, truncated) = supplement.matching("notes", 10);
    let names: Vec<&str> = found.iter().map(|hit| hit.name.as_str()).collect();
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
            .iter()
            .all(|hit| hit.relative.as_deref() == Some("alpha")),
        "matches below carry the folder they were found in"
    );
    assert!(!truncated);

    let (capped, capped_truncated) = supplement.matching("notes", 1);
    assert_eq!(capped.len(), 1);
    assert!(
        capped_truncated,
        "the cut drops matches, so the count is a floor"
    );
}

/// Repeated keystroke-driven finds for one folder start one walk: while it
/// builds, after it lands clean, and on a direct `build`. An invalidation
/// of the same folder forgets the remembered root, so the next find does
/// start a second walk.
#[test]
fn repeated_finds_for_one_folder_walk_once_until_invalidated() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.md"), "x").unwrap();
    let root = dir.path().to_path_buf();
    let mut finder = Finder::default();

    finder.find(&root, "notes", 10, true);
    let generation = finder.generation;
    assert_eq!(generation, 1, "the first find starts the walk");
    for query in ["notes", "note", "notes.md"] {
        finder.find(&root, query, 10, true);
    }
    assert_eq!(
        finder.generation, generation,
        "keystrokes during the walk start no second walk"
    );

    // Wait for the index and its supplement to land and be taken.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while finder.is_building() {
        finder.land();
        assert!(
            std::time::Instant::now() < until,
            "the walk did not finish in ten seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    finder.land();
    assert!(
        !finder.stale,
        "a landed walk with its supplement is served clean"
    );

    for query in ["notes", "note", "notes.md"] {
        finder.find(&root, query, 10, true);
    }
    finder.build(&root);
    assert_eq!(
        finder.generation, generation,
        "an unchanged folder starts no second index or supplement walk"
    );

    finder.invalidate(&root);
    finder.find(&root, "notes", 10, true);
    assert_eq!(
        finder.generation,
        generation + 1,
        "invalidation lets the next keystroke legitimately re-ask"
    );
    assert_eq!(
        finder.building.as_deref(),
        Some(root.as_path()),
        "and the re-ask is the walk in flight"
    );
}

/// An invalidation that lands while the first walk is still in flight must
/// not strand the folder: the poll that lands the reload searches before
/// `land` runs, so the very next `find` has to start the replacement walk
/// even though nothing has landed yet.
#[test]
fn invalidation_mid_build_lets_the_next_find_rebuild_at_once() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.md"), "x").unwrap();
    let root = dir.path().to_path_buf();
    let mut finder = Finder::default();

    finder.find(&root, "notes", 10, true);
    assert_eq!(finder.generation, 1, "the first find starts the walk");

    finder.invalidate(&root);
    finder.find(&root, "notes", 10, true);
    assert_eq!(
        finder.generation, 2,
        "a find straight after a mid-build invalidation starts the replacement walk"
    );
    assert_eq!(
        finder.building.as_deref(),
        Some(root.as_path()),
        "and the replacement is the walk in flight"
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
