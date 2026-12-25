use super::super::super::browser::EntryInfo;
use super::super::super::{read, with};
use super::super::{BASE, Item, at};
use std::path::{Path, PathBuf};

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
    with(|tree| {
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
        let read = read::read_dir(Path::new("/perfbench")).expect("bench folder lists");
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
            let read = read::read_dir(&dir).expect("filler folder lists");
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
            with(|tree| {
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
            with(|tree| {
                for entry in entries {
                    tree.land(dir, entry);
                }
                tree.prune_absent(dir, &seen);
            });
            samples.push(started.elapsed());
            assert_eq!(
                with(|tree| tree.children(dir).len()),
                rows,
                "every listed row stays indexed"
            );
            black_box(with(|tree| tree.find(&seen[0]).is_some()));
        }
        samples.sort();
        println!(
            "perf web granted listing land+prune rows={rows} median: {:?} (reps={reps})",
            samples[samples.len() / 2]
        );
    }
}
