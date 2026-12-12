//! Times landing one granted-folder listing into the web tree.
//!
//! The landing path is `grant.rs`: a folder listing arrives, every row is
//! landed, then absent rows are pruned. This bench replays that landing
//! against a fresh fixture per rep: N=20_046 items before the landing
//! (the seeded demo tree, 19_020 filler items in 19 folders of 1_000
//! files, and 1_003 items under the granted folder), a k=1_000 entry
//! listing for `/granted` (500 rows upsert existing files, 500 are new),
//! and a prune that drops 500 absent files, an absent folder with its
//! child, and one child below a file that the listing now turns up.

use super::super::browser::EntryInfo;
use super::*;

/// Entries in one landing, and rows per filler folder.
const K: usize = 1_000;
const FILLER_DIRS: usize = 19;
const FILLER_FILES: usize = 1_000;
const REPS: usize = 5;

fn fixture_item(path: PathBuf, is_dir: bool, len: u64) -> Item {
    Item {
        path,
        is_dir,
        len,
        content: Vec::new(),
        modified: at(BASE),
        readonly: false,
        fetched: true,
    }
}

fn landing_tree() -> Tree {
    let mut tree = seed();
    tree.items
        .push(fixture_item(PathBuf::from("/perffiller"), true, 0));
    for j in 0..FILLER_DIRS {
        tree.items.push(fixture_item(
            PathBuf::from(format!("/perffiller/sub{j:02}")),
            true,
            0,
        ));
        for i in 0..FILLER_FILES {
            tree.items.push(fixture_item(
                PathBuf::from(format!("/perffiller/sub{j:02}/file{i:04}.txt")),
                false,
                i as u64,
            ));
        }
    }
    tree.items
        .push(fixture_item(PathBuf::from("/granted/olddir"), true, 0));
    tree.items.push(fixture_item(
        PathBuf::from("/granted/olddir/inner.txt"),
        false,
        1,
    ));
    // The granted rows sit at the tree end, past all the filler.
    for i in 0..K {
        tree.items.push(fixture_item(
            PathBuf::from(format!("/granted/file{i:04}.txt")),
            false,
            i as u64,
        ));
    }
    tree.items.push(fixture_item(
        PathBuf::from("/granted/file0000.txt/child"),
        false,
        1,
    ));
    tree
}

fn listing_entries() -> Vec<EntryInfo> {
    let mut entries = Vec::with_capacity(K);
    for i in 0..K / 2 {
        entries.push(EntryInfo {
            name: format!("file{i:04}.txt"),
            dir: false,
            size: i as u64,
            modified: Some(1_793_000_000_000.0),
            text: None,
        });
    }
    for i in K / 2..K {
        entries.push(EntryInfo {
            name: format!("new{i:04}.txt"),
            dir: false,
            size: i as u64,
            modified: Some(1_793_000_000_000.0),
            text: None,
        });
    }
    entries
}

/// Lands a listing the way the browser callback in `grant.rs` does.
fn apply_listing(tree: &mut Tree, dir: &Path, entries: Vec<EntryInfo>) {
    let seen: Vec<PathBuf> = entries.iter().map(|entry| dir.join(&entry.name)).collect();
    for entry in entries {
        tree.land(dir, entry);
    }
    tree.prune_absent(dir, &seen);
}

/// Perf bench (ignored; no wasm test runner in repo — CI only
/// compile-checks it with `cargo check --target wasm32-unknown-unknown
/// --tests`). Times one k=1_000 listing landing plus prune into the
/// N=20_046 fixture above, median of 5 reps on a fresh tree each rep.
///
/// Deterministic operation counts this bench exists to eliminate (per
/// landing of k entries into an N-item tree; formula first, then this
/// fixture at N≈20_000, k=1_000):
/// - `land` per entry: a linear `find(dir)` plus a linear
///   `find_mut(path)` — 2 scans per entry, so ~k·N path compares for the
///   upsert scan alone (fixture: ~19_800_000 compares, the granted rows
///   at the tree end and the 500 new rows scanning to the end);
/// - `prune_absent` membership: two passes over the direct children,
///   each testing `seen.contains` on a Vec — ~2·(direct children)·k/2
///   compares (fixture: ~1_250_000 compares over 1_001 direct children);
/// - `prune_absent` retain: one pass over all N items, each testing
///   `.any(starts_with)` over every absent root and every turned-file
///   root — ~N·(absent + turned) compares (fixture: ~30_000_000 compares
///   for 501 absent and 1_000 turned roots over 20_546 items).
///
/// Total on the old path: ~5×10^7 path compares for one landing. The fix
/// replaces them with one O(N) index build, O(1) hash lookups per entry,
/// and a single-pass prune keyed by each item's direct-child ancestor.
#[test]
#[ignore = "perf bench: wasm-only tree, no wasm test runner in repo"]
fn perf_web_listing_land() {
    use std::hint::black_box;
    use std::time::Instant;

    let mut warmup = landing_tree();
    assert_eq!(warmup.items.len(), 20_046, "warmup: fixture size");
    apply_listing(&mut warmup, Path::new("/granted"), listing_entries());
    assert_eq!(warmup.items.len(), 20_043, "warmup: landing+prune result");
    assert_eq!(
        warmup.children(Path::new("/granted")).len(),
        K,
        "warmup: granted rows after landing"
    );
    assert!(warmup.find(Path::new("/granted/file0499.txt")).is_some());
    assert!(warmup.find(Path::new("/granted/file0500.txt")).is_none());
    assert!(warmup.find(Path::new("/granted/new0500.txt")).is_some());
    assert!(warmup.find(Path::new("/granted/olddir")).is_none());
    assert!(
        warmup
            .find(Path::new("/granted/olddir/inner.txt"))
            .is_none()
    );
    assert!(
        warmup
            .find(Path::new("/granted/file0000.txt/child"))
            .is_none()
    );

    let median = |mut durations: Vec<std::time::Duration>| {
        durations.sort();
        durations[REPS / 2]
    };

    let mut durations = Vec::new();
    for _ in 0..REPS {
        let mut tree = landing_tree();
        let entries = listing_entries();
        let started = Instant::now();
        apply_listing(&mut tree, Path::new("/granted"), entries);
        durations.push(started.elapsed());
        black_box(tree.items.len());
    }
    println!(
        "perf web listing land+prune median: {:?} (k={K}, reps={REPS})",
        median(durations)
    );
}
