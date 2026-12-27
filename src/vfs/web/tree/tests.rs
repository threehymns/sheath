use super::super::browser::EntryInfo;
use super::*;

fn tree_with_fetched_file() -> Tree {
    let mut tree = seed();
    tree.items.push(Item {
        path: PathBuf::from("/granted/notes.txt"),
        is_dir: false,
        len: 3,
        content: b"old".to_vec(),
        modified: at(1_700_000_000),
        readonly: false,
        fetched: true,
    });
    tree
}

fn entry(modified_seconds: u64, text: Option<&str>) -> EntryInfo {
    EntryInfo {
        name: "notes.txt".to_owned(),
        dir: false,
        size: 3,
        modified: Some((modified_seconds * 1000) as f64),
        text: text.map(str::to_owned),
    }
}

fn named_entry(name: &str, is_dir: bool, size: u64) -> EntryInfo {
    EntryInfo {
        name: name.to_owned(),
        dir: is_dir,
        size,
        modified: None,
        text: None,
    }
}

#[test]
fn relisting_with_a_new_modified_time_drops_fetched_bytes() {
    let mut tree = tree_with_fetched_file();
    tree.land(Path::new("/granted"), entry(1_700_000_060, None));
    let item = tree
        .find(Path::new("/granted/notes.txt"))
        .expect("row survives");
    assert!(!item.fetched);
    assert!(item.content.is_empty());
    assert_eq!(item.modified, at(1_700_000_060));
}

#[test]
fn relisting_with_the_same_modified_time_keeps_fetched_bytes() {
    let mut tree = tree_with_fetched_file();
    tree.land(Path::new("/granted"), entry(1_700_000_000, None));
    let item = tree
        .find(Path::new("/granted/notes.txt"))
        .expect("row survives");
    assert!(item.fetched);
    assert_eq!(item.content, b"old");
}

#[test]
fn relisting_with_text_keeps_the_new_bytes_despite_a_new_modified_time() {
    let mut tree = tree_with_fetched_file();
    tree.land(Path::new("/granted"), entry(1_700_000_060, Some("new")));
    let item = tree
        .find(Path::new("/granted/notes.txt"))
        .expect("row survives");
    assert!(item.fetched);
    assert_eq!(item.content, b"new");
}

#[test]
fn landing_a_listing_prunes_absent_rows_and_turned_file_descendants() {
    let mut tree = seed();
    tree.items
        .push(bench_item(PathBuf::from("/granted/keep.txt"), false, 3));
    tree.items
        .push(bench_item(PathBuf::from("/granted/gone.txt"), false, 3));
    tree.items
        .push(bench_item(PathBuf::from("/granted/gone_dir"), true, 0));
    tree.items.push(bench_item(
        PathBuf::from("/granted/gone_dir/inner.txt"),
        false,
        1,
    ));
    tree.items.push(bench_item(
        PathBuf::from("/granted/keep.txt/child"),
        false,
        1,
    ));
    tree.items
        .push(bench_item(PathBuf::from("/granted/keep_dir"), true, 0));
    tree.items.push(bench_item(
        PathBuf::from("/granted/keep_dir/inner.txt"),
        false,
        1,
    ));
    tree.listed.insert(PathBuf::from("/granted/gone_dir"));
    tree.listed.insert(PathBuf::from("/granted/keep.txt"));
    tree.listed.insert(PathBuf::from("/granted/keep_dir"));
    let entries = vec![
        named_entry("keep.txt", false, 3),
        named_entry("keep_dir", true, 0),
        named_entry("new.txt", false, 1),
    ];
    tree.land_listing(Path::new("/granted"), entries);
    assert!(tree.find(Path::new("/granted/keep.txt")).is_some());
    assert!(tree.find(Path::new("/granted/new.txt")).is_some());
    assert!(tree.find(Path::new("/granted/gone.txt")).is_none());
    assert!(tree.find(Path::new("/granted/gone_dir")).is_none());
    assert!(
        tree.find(Path::new("/granted/gone_dir/inner.txt"))
            .is_none()
    );
    assert!(tree.find(Path::new("/granted/keep.txt/child")).is_none());
    assert!(
        tree.find(Path::new("/granted/keep_dir/inner.txt"))
            .is_some()
    );
    assert!(tree.listed.contains(Path::new("/granted/keep_dir")));
    assert!(!tree.listed.contains(Path::new("/granted/gone_dir")));
    assert!(!tree.listed.contains(Path::new("/granted/keep.txt")));
}

#[test]
fn landing_for_a_gone_folder_prunes_but_lands_nowhere() {
    let mut tree = seed();
    tree.items.push(bench_item(
        PathBuf::from("/granted/missing/orphan.txt"),
        false,
        1,
    ));
    tree.items.push(bench_item(
        PathBuf::from("/granted/missing/orphan.txt/child"),
        false,
        1,
    ));
    tree.listed.insert(PathBuf::from("/granted/missing"));
    tree.listed
        .insert(PathBuf::from("/granted/missing/orphan.txt"));
    let entries = vec![named_entry("other.txt", false, 1)];
    tree.land_listing(Path::new("/granted/missing"), entries);
    assert!(tree.find(Path::new("/granted/missing/other.txt")).is_none());
    assert!(
        tree.find(Path::new("/granted/missing/orphan.txt"))
            .is_none()
    );
    assert!(
        tree.find(Path::new("/granted/missing/orphan.txt/child"))
            .is_none()
    );
    assert!(tree.listed.contains(Path::new("/granted/missing")));
    assert!(
        !tree
            .listed
            .contains(Path::new("/granted/missing/orphan.txt"))
    );
}

fn bench_item(path: PathBuf, is_dir: bool, len: u64) -> Item {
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

/// Perf bench (ignored; no wasm test runner in repo — CI only
/// compile-checks it with `cargo check --target wasm32-unknown-unknown
/// --tests`). Times the navigation loop (`read_dir` + per-row
/// `metadata()`, as `Entry::read` does) and a `folder_size`-style subtree
/// walk (`file_type()` then `metadata()` per file, as `app/size.rs` does)
/// over a fixture adding ~20_000 items to the seeded tree: one folder of
/// k=1_000 rows (`/perfbench`) and 19 filler folders of 1_000 files under
/// `/perffiller` (19_000 files) for the subtree walk. Prints the median
/// of 5 reps.
///
/// Deterministic operation counts this bench exists to eliminate (per
/// navigation of the k-row folder in an N-item tree; formula first, then
/// this fixture at N≈20_000, k=1_000):
/// - linear `find`s from per-row `metadata()`: k → 0 (fixture: 1_000 → 0),
///   i.e. ~k·N/2 compares on average, ~k·N at the tree end → 0
///   (fixture at tree end, filler first: ~19_500_000 → 0);
/// - `normalize` allocations from per-row `metadata()`: ≥k → 0
///   (fixture: ≥1_000 → 0);
/// - discarded `children()` sort compares: ~k·log2(k) → 0 per `read_dir`
///   (fixture: ~10_000 → 0), paid again per subfolder in the subtree walk;
/// - `folder_size` subtree: 2 `find`s per file (`file_type()` + `metadata()`)
///   → 0 (fixture subtree: 38_000 → 0 finds over 19_000 files).
/// `children()` still scans all N items per `read_dir` (no index yet);
/// those parent compares remain after the fix and are not counted above.
#[test]
#[ignore = "perf bench: wasm-only tree, no wasm test runner in repo"]
fn perf_read_dir_metadata_and_folder_size() {
    use std::hint::black_box;
    use std::time::Instant;

    const K: usize = 1_000;
    const FILLER_DIRS: usize = 19;
    const REPS: usize = 5;

    // Filler first, so `/perfbench` rows sit at the tree end (see counts above).
    super::super::with(|tree| {
        tree.items
            .push(bench_item(PathBuf::from("/perffiller"), true, 0));
        for j in 0..FILLER_DIRS {
            tree.items.push(bench_item(
                PathBuf::from(format!("/perffiller/sub{j:02}")),
                true,
                0,
            ));
            for i in 0..K {
                tree.items.push(bench_item(
                    PathBuf::from(format!("/perffiller/sub{j:02}/file{i:04}.txt")),
                    false,
                    i as u64,
                ));
            }
        }
        tree.items
            .push(bench_item(PathBuf::from("/perfbench"), true, 0));
        for i in 0..K {
            tree.items.push(bench_item(
                PathBuf::from(format!("/perfbench/file{i:04}.txt")),
                false,
                i as u64,
            ));
        }
    });

    let median = |mut durations: Vec<std::time::Duration>| {
        durations.sort();
        durations[REPS / 2]
    };

    let navigation = || {
        let mut total_len = 0u64;
        let read =
            super::super::read::read_dir(Path::new("/perfbench")).expect("bench folder lists");
        for entry in read.flatten() {
            total_len += entry.metadata().expect("row metadata").len();
        }
        total_len
    };
    assert_eq!(navigation(), 499_500, "warmup: every bench row counted");
    let mut durations = Vec::new();
    for _ in 0..REPS {
        let started = Instant::now();
        let total_len = navigation();
        durations.push(started.elapsed());
        black_box(total_len);
    }
    println!(
        "perf web navigation read_dir+metadata median: {:?} (k={K}, reps={REPS})",
        median(durations)
    );

    let subtree = || {
        let mut bytes = 0u64;
        let mut items = 0usize;
        let mut stack = vec![PathBuf::from("/perffiller")];
        while let Some(dir) = stack.pop() {
            let read = super::super::read::read_dir(&dir).expect("filler folder lists");
            for entry in read.flatten() {
                items += 1;
                let file_type = entry.file_type().expect("row file type");
                if file_type.is_dir() {
                    stack.push(entry.path());
                } else if file_type.is_file() {
                    bytes += entry.metadata().expect("row metadata").len();
                }
            }
        }
        (bytes, items)
    };
    assert_eq!(
        subtree(),
        (9_490_500, 19_019),
        "warmup: whole fixture walked"
    );
    let mut durations = Vec::new();
    for _ in 0..REPS {
        let started = Instant::now();
        let walked = subtree();
        durations.push(started.elapsed());
        black_box(walked);
    }
    println!(
        "perf web folder_size subtree median: {:?} (files={}, reps={REPS})",
        median(durations),
        FILLER_DIRS * K
    );
}
