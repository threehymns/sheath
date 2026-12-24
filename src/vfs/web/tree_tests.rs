use super::super::browser::EntryInfo;
use super::*;
use std::collections::HashMap;

fn tree_with_fetched_file() -> Tree {
    let mut tree = seed();
    tree.push_new(Item {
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

fn named(name: &str, dir: bool) -> EntryInfo {
    EntryInfo {
        name: name.to_owned(),
        dir,
        size: if dir { 0 } else { 1 },
        modified: Some(1_700_000_000_000.0),
        text: None,
    }
}

fn assert_indexes(tree: &Tree) {
    let mut expected = HashMap::new();
    let mut parent_links = 0usize;
    for (index, slot) in tree.items.iter().enumerate() {
        let Some(item) = slot else {
            continue;
        };
        assert_eq!(tree.by_path.get(&item.path), Some(&index));
        expected.insert(item.path.clone(), index);
        if let Some(parent) = item.path.parent() {
            let siblings = tree
                .children
                .get(parent)
                .unwrap_or_else(|| panic!("{} has a child index", parent.display()));
            assert_eq!(
                siblings.iter().filter(|&&sibling| sibling == index).count(),
                1,
                "{} is indexed once under its parent",
                item.path.display()
            );
            parent_links += 1;
        }
    }
    assert_eq!(tree.by_path.len(), expected.len());
    assert_eq!(tree.iter().count(), expected.len());
    assert_eq!(
        tree.children.values().map(Vec::len).sum::<usize>(),
        parent_links
    );
    for (parent, children) in &tree.children {
        for &index in children {
            let item = tree.items[index].as_ref().expect("child slot is live");
            assert_eq!(item.path.parent(), Some(parent.as_path()));
            assert_eq!(tree.by_path.get(&item.path), Some(&index));
        }
    }
}

fn child_names(tree: &Tree, dir: &str) -> Vec<String> {
    tree.children(Path::new(dir))
        .iter()
        .map(|item| {
            item.path
                .file_name()
                .expect("child has a name")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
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
    assert_indexes(&tree);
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
    assert_indexes(&tree);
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
    assert_indexes(&tree);
}

#[test]
fn landing_upserts_without_duplicating_children_or_indexes() {
    let mut tree = seed();
    tree.land(Path::new("/granted"), named("one.txt", false));
    tree.land(Path::new("/granted"), named("two.txt", false));
    tree.land(Path::new("/granted"), named("one.txt", false));
    assert_eq!(child_names(&tree, "/granted"), ["one.txt", "two.txt"]);
    assert_indexes(&tree);
}

#[test]
fn insert_put_and_relocate_keep_path_and_parent_indexes_consistent() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/dir"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/a.txt"), false, b"a".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/b.txt"), false, b"b".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/file.txt"), false, b"one".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/other.txt"), false, b"two".to_vec())
        .unwrap();
    tree.put(PathBuf::from("/granted/put.txt"), b"put".to_vec());
    assert_eq!(
        child_names(&tree, "/granted"),
        ["dir", "file.txt", "other.txt", "put.txt"]
    );
    assert_eq!(child_names(&tree, "/granted/dir"), ["a.txt", "b.txt"]);
    assert_indexes(&tree);

    tree.relocate(Path::new("/granted/dir"), Path::new("/tmp/moved"))
        .unwrap();
    assert!(tree.find(Path::new("/granted/dir")).is_none());
    assert!(tree.find(Path::new("/granted/dir/a.txt")).is_none());
    assert_eq!(
        tree.find(Path::new("/tmp/moved/a.txt")).unwrap().content,
        b"a"
    );
    assert_eq!(child_names(&tree, "/tmp/moved"), ["a.txt", "b.txt"]);
    assert!(!child_names(&tree, "/granted").contains(&"dir".to_owned()));
    assert!(child_names(&tree, "/tmp").contains(&"moved".to_owned()));
    assert_indexes(&tree);

    tree.relocate(
        Path::new("/granted/file.txt"),
        Path::new("/granted/other.txt"),
    )
    .unwrap();
    assert!(tree.find(Path::new("/granted/file.txt")).is_none());
    assert_eq!(
        tree.find(Path::new("/granted/other.txt")).unwrap().content,
        b"one"
    );
    assert_eq!(
        child_names(&tree, "/granted"),
        ["other.txt", "put.txt"],
        "replacing a file keeps one indexed row and the source slot's order"
    );
    assert_indexes(&tree);
}

#[test]
fn prune_removes_absent_subtrees_and_descendants_of_turned_files() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/dir"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/keep"), true, Vec::new())
        .unwrap();
    tree.insert(
        PathBuf::from("/granted/dir/keep/deep.txt"),
        false,
        Vec::new(),
    )
    .unwrap();
    tree.insert(PathBuf::from("/granted/dir/drop"), true, Vec::new())
        .unwrap();
    tree.insert(
        PathBuf::from("/granted/dir/drop/deep.txt"),
        false,
        Vec::new(),
    )
    .unwrap();
    tree.push_new(Item {
        path: PathBuf::from("/granted/dir/turn"),
        is_dir: false,
        len: 0,
        content: Vec::new(),
        modified: at(BASE),
        readonly: false,
        fetched: true,
    });
    tree.push_new(Item {
        path: PathBuf::from("/granted/dir/turn/stale.txt"),
        is_dir: false,
        len: 0,
        content: Vec::new(),
        modified: at(BASE),
        readonly: false,
        fetched: true,
    });
    tree.listed.insert(PathBuf::from("/granted/dir"));
    tree.listed.insert(PathBuf::from("/granted/dir/drop"));
    tree.listed.insert(PathBuf::from("/granted/dir/keep"));
    assert_indexes(&tree);

    let seen = vec![
        PathBuf::from("/granted/dir/keep"),
        PathBuf::from("/granted/dir/turn"),
    ];
    tree.prune_absent(Path::new("/granted/dir"), &seen);
    assert!(tree.find(Path::new("/granted/dir/keep/deep.txt")).is_some());
    assert!(tree.find(Path::new("/granted/dir/drop")).is_none());
    assert!(tree.find(Path::new("/granted/dir/drop/deep.txt")).is_none());
    assert!(tree.find(Path::new("/granted/dir/turn")).is_some());
    assert!(
        tree.find(Path::new("/granted/dir/turn/stale.txt"))
            .is_none()
    );
    assert!(tree.listed.contains(Path::new("/granted/dir/keep")));
    assert!(!tree.listed.contains(Path::new("/granted/dir/drop")));
    assert_eq!(
        child_names(&tree, "/granted/dir"),
        ["keep", "turn"],
        "pruning keeps the remaining rows in their old order"
    );
    assert_indexes(&tree);
}

#[test]
fn an_empty_listed_folder_turned_into_a_file_loses_its_listing_mark() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/turn"), true, Vec::new())
        .unwrap();
    tree.listed.insert(PathBuf::from("/granted/turn"));
    tree.land(Path::new("/granted"), named("turn", false));
    tree.prune_absent(Path::new("/granted"), &[PathBuf::from("/granted/turn")]);
    assert!(
        !tree.listed.contains(Path::new("/granted/turn")),
        "a file is not a listed shared folder"
    );
    assert_eq!(child_names(&tree, "/granted"), ["turn"]);
    assert_indexes(&tree);
}

#[test]
fn removal_and_ensure_dir_keep_indexes_consistent_at_scale() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/a"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/a/b"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/a/b/c.txt"), false, Vec::new())
        .unwrap();
    tree.remove_subtree(Path::new("/granted/a"), false);
    assert!(tree.find(Path::new("/granted/a")).is_some());
    assert!(tree.find(Path::new("/granted/a/b")).is_none());
    assert!(tree.find(Path::new("/granted/a/b/c.txt")).is_none());
    assert!(tree.children(Path::new("/granted/a")).is_empty());
    assert_indexes(&tree);
    tree.remove_subtree(Path::new("/granted/a"), true);
    assert!(tree.find(Path::new("/granted/a")).is_none());

    // Repeated one-file create/delete churn must not retain an unbounded hole list.
    for i in 0..200 {
        let path = PathBuf::from(format!("/granted/churn-{i}.txt"));
        tree.insert(path.clone(), false, Vec::new()).unwrap();
        assert!(tree.remove_path(&path));
    }
    assert!(
        tree.items.len() <= tree.by_path.len().saturating_mul(2) + 64,
        "holes are compacted instead of growing forever"
    );
    assert_indexes(&tree);

    ensure_dir(
        &mut tree,
        Path::new("/home/you/Projects/sheath/src/new/deep"),
    );
    assert!(
        tree.find(Path::new("/home/you/Projects/sheath/src/new/deep"))
            .is_some()
    );
    assert_eq!(
        child_names(&tree, "/home/you/Projects/sheath/src/new"),
        ["deep"]
    );
    let mut dir = PathBuf::from("/granted/bulk");
    tree.insert(dir.clone(), true, Vec::new()).unwrap();
    for i in 0..20_000 {
        dir.push(format!("file{i:05}.txt"));
        tree.insert(dir.clone(), false, Vec::new()).unwrap();
        dir.pop();
    }
    assert_eq!(tree.children(Path::new("/granted/bulk")).len(), 20_000);
    assert_indexes(&tree);
    tree.remove_subtree(Path::new("/granted/bulk"), true);
    assert!(tree.find(Path::new("/granted/bulk")).is_none());
    assert!(
        tree.find(Path::new("/granted/bulk/file19999.txt"))
            .is_none()
    );
    assert_indexes(&tree);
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
#[test]
#[ignore = "perf bench: wasm-only tree, no wasm test runner in repo"]
fn perf_read_dir_metadata_and_folder_size() {
    use std::hint::black_box;
    use std::time::Instant;

    const K: usize = 1_000;
    const FILLER_DIRS: usize = 19;
    const REPS: usize = 5;

    // Filler first, so `/perfbench` rows sit at the tree end.
    super::super::with(|tree| {
        tree.push_new(bench_item(PathBuf::from("/perffiller"), true, 0));
        for j in 0..FILLER_DIRS {
            tree.push_new(bench_item(
                PathBuf::from(format!("/perffiller/sub{j:02}")),
                true,
                0,
            ));
            for i in 0..K {
                tree.push_new(bench_item(
                    PathBuf::from(format!("/perffiller/sub{j:02}/file{i:04}.txt")),
                    false,
                    i as u64,
                ));
            }
        }
        tree.push_new(bench_item(PathBuf::from("/perfbench"), true, 0));
        for i in 0..K {
            tree.push_new(bench_item(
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

/// Times the exact shared-folder callback path: `land` for every listed row,
/// then `prune_absent` with the same seen paths, over 1k, 4k and 20k rows.
/// The old linear `find`/`children`/`seen.contains` loops grew quadratically;
/// with indexes a full no-change listing is linear in the row count.
#[test]
#[ignore = "perf bench: wasm-only tree, no wasm test runner in repo"]
fn perf_landing_and_prune() {
    use std::hint::black_box;
    use std::time::Instant;

    let dir = Path::new("/granted/big");
    for (rows, reps) in [(1_000usize, 5usize), (4_000, 3), (20_000, 1)] {
        let mut samples = Vec::with_capacity(reps);
        for _ in 0..reps {
            super::super::with(|tree| {
                tree.remove_subtree(dir, true);
                tree.insert(dir.to_path_buf(), true, Vec::new()).unwrap();
            });
            let entries: Vec<EntryInfo> = (0..rows)
                .map(|i| EntryInfo {
                    name: format!("file{i:05}.txt"),
                    dir: false,
                    size: i as u64,
                    modified: Some(1_700_000_000_000.0),
                    text: None,
                })
                .collect();
            let seen: Vec<PathBuf> = entries.iter().map(|entry| dir.join(&entry.name)).collect();
            let started = Instant::now();
            super::super::with(|tree| {
                for entry in entries {
                    tree.land(dir, entry);
                }
                tree.prune_absent(dir, &seen);
            });
            samples.push(started.elapsed());
            assert_eq!(
                super::super::with(|tree| tree.children(dir).len()),
                rows,
                "every listed row stays indexed"
            );
            black_box(super::super::with(|tree| tree.find(&seen[0]).is_some()));
        }
        samples.sort();
        println!(
            "perf web granted listing land+prune rows={rows} median: {:?} (reps={reps})",
            samples[samples.len() / 2]
        );
    }
}
