//! Times of the fff index build behind a recursive search, ignored by default, plus the
//! ranking fixture that pins the order a search returns, and the find-index
//! rebuild churn bench.
//!
//! Run the bench with:
//!
//! ```sh
//! cargo test --release perf_find_index_git -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_find_rebuild_churn -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use rune::TextEdit;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("-c")
        .arg("user.name=t")
        .arg("-c")
        .arg("user.email=t@example.com")
        .arg("-c")
        .arg("init.defaultBranch=main")
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-q"]);
}

/// One cold index build: a fresh app over `dir`, a search asked, and the walk landed.
/// The app's own setup (its folder scan) is outside the clock.
fn timed_build_ms(dir: &TempDir, query: &str) -> f64 {
    let mut app = app(dir);
    app.search.text = query.into();
    let at = Instant::now();
    app.apply_filter();
    app.settle_find();
    let ms = at.elapsed().as_secs_f64() * 1e3;
    app.apply_filter();
    assert!(
        !app.listing.is_empty(),
        "the landed index serves matches for `{query}`"
    );
    black_box(app.listing.len());
    ms
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn bench(label: &str, dir: &TempDir, query: &str) {
    timed_build_ms(dir, query);
    let samples: Vec<f64> = (0..7).map(|_| timed_build_ms(dir, query)).collect();
    println!(
        "perf_find_index_git {label}: {:.2} ms median (samples {:?})",
        median_ms(samples.clone()),
        samples
            .iter()
            .map(|s| format!("{s:.1}"))
            .collect::<Vec<_>>()
    );
    println!(
        "perf_find_index_git {label} MEDIAN_MS {:.2}",
        median_ms(samples)
    );
}

/// A git repo with one commit and 5,000 untracked files landed after it, the flat 20,000-file
/// non-git control, and a tracked repo whose last ten commits each touch 50 files (the shape
/// fff's git-recency walk diffs). Each line is one cold `settle_find` index build.
#[test]
#[ignore]
fn perf_find_index_git() {
    let dirty = tempfile::tempdir().unwrap();
    init_repo(dirty.path());
    fs::write(dirty.path().join("seed-notes.md"), "x").unwrap();
    git(dirty.path(), &["add", "-A"]);
    git(dirty.path(), &["commit", "-qm", "seed"]);
    for i in 0..5_000 {
        fs::write(dirty.path().join(format!("dirty-notes-{i:04}.txt")), "x").unwrap();
    }
    bench("git_dirty_5k", &dirty, "notes");

    let flat = long_folder(20_000);
    bench("flat_20k_nongit", &flat, "file1");

    let history = tempfile::tempdir().unwrap();
    init_repo(history.path());
    for i in 0..5_000 {
        fs::write(history.path().join(format!("file{i:05}.txt")), "x").unwrap();
    }
    git(history.path(), &["add", "-A"]);
    git(history.path(), &["commit", "-qm", "seed"]);
    for round in 0..10 {
        for i in 0..50 {
            fs::write(
                history.path().join(format!("file{i:05}.txt")),
                format!("round {round}\n"),
            )
            .unwrap();
        }
        git(history.path(), &["add", "-A"]);
        git(
            history.path(),
            &["commit", "-qm", &format!("touch {round}")],
        );
    }
    bench("git_history_10x50", &history, "file00");
}

/// The names a search for `query` returns, best first, over an app opened on `dir`.
fn ranked_names(dir: &TempDir, query: &str) -> Vec<String> {
    let mut app = app(dir);
    app.search.text = query.into();
    app.apply_filter();
    app.settle_find();
    app.apply_filter();
    (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .map(|entry| entry.name.clone())
        .collect()
}

fn notes_tree(dir: &Path) {
    fs::create_dir_all(dir.join("alpha").join("deep")).unwrap();
    fs::write(dir.join("notes.md"), "x").unwrap();
    fs::write(dir.join("alpha").join("notes-old.md"), "x").unwrap();
    fs::write(
        dir.join("alpha").join("deep").join("notes-elsewhere.md"),
        "x",
    )
    .unwrap();
}

/// Ranking is the fuzzy score's alone: the same tree ranks the same way with no repo, in a
/// clean repo whose one commit touched every match equally, and across a rebuild. Nothing
/// here may ride on a per-rebuild git walk breaking ties.
#[test]
fn search_ranking_is_stable_with_and_without_a_repo() {
    let plain = tempfile::tempdir().unwrap();
    notes_tree(plain.path());
    let expected = ranked_names(&plain, "notes");
    let mut sorted = expected.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        ["notes-elsewhere.md", "notes-old.md", "notes.md"],
        "every notes file is found: {expected:?}"
    );
    assert_eq!(
        ranked_names(&plain, "notes"),
        expected,
        "a fresh index ranks a non-git tree the same way"
    );

    let repo = tempfile::tempdir().unwrap();
    notes_tree(repo.path());
    init_repo(repo.path());
    git(repo.path(), &["add", "-A"]);
    git(repo.path(), &["commit", "-qm", "all notes"]);
    assert_eq!(
        ranked_names(&repo, "notes"),
        expected,
        "a clean repo whose commit touched every match ranks it the same way"
    );
    assert_eq!(
        ranked_names(&repo, "notes"),
        expected,
        "a rebuild of the repo index keeps that order"
    );
}

// Watcher churn while a recursive search shows: writes keep landing in the
// watched tree (in an ignored `target/` folder, alternating with a visible
// notes file), each one reloads the folder and drops the search index, and
// the next search asks for a full fff rebuild. This times fixed 2s windows
// of that loop -- `reload` + `apply_filter` + `settle_find`, which is the
// watcher -> reload -> `finder.invalidate` -> next-find-rebuilds chain --
// with a 10ms pause between cycles, the cadence of the incoming writes.
// The median cycle is one rebuild's wall time (plus whatever delay the
// index build itself waits out before starting), and the cycle count in
// the fixed window is how many full-tree rebuilds the churn drives: a
// build that waits out a quiet period before starting runs far fewer of
// them, at the price of that wait on the one rebuild that does run. The
// tree is nested (100 folders under the root) so the folder scan `reload`
// also asks for stays cheap and the timed cost is the recursive index
// walk. Report only: no threshold asserted, CI noise is not a gate.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_find_rebuild_churn() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("churn.txt"), "x").unwrap();
    for sub in 0..100 {
        let folder = dir.path().join(format!("sub{sub:03}"));
        std::fs::create_dir(&folder).unwrap();
        for i in 0..150 {
            std::fs::write(folder.join(format!("zz-{sub:03}-{i:03}.txt")), "x").unwrap();
        }
        for i in 0..20 {
            std::fs::write(folder.join(format!("notes-{sub:03}-{i:02}.txt")), "x").unwrap();
        }
    }
    let visible = dir.path().join("sub000/notes-000-00.txt");

    let mut app = app(&dir);
    app.search = TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();
    let settled_rows = app.listing.len();
    assert!(
        settled_rows > 0,
        "the bench needs the settled index answering the search"
    );

    // One churn cycle: a write lands, the folder reloads (invalidating the
    // index), the search asks again, and the rebuild is waited out.
    let mut cycle = 0usize;
    let mut churn = |app: &mut crate::app::App| {
        if cycle.is_multiple_of(2) {
            std::fs::write(target.join("churn.txt"), format!("{cycle}")).unwrap();
        } else {
            std::fs::write(&visible, format!("{cycle}")).unwrap();
        }
        cycle += 1;
        let at = Instant::now();
        app.reload();
        app.apply_filter();
        app.settle_find();
        at.elapsed().as_secs_f64() * 1e3
    };
    // Warm-up cycles, outside the timed window.
    for _ in 0..2 {
        black_box(churn(&mut app));
    }

    let window = Duration::from_secs(2);
    let start = Instant::now();
    let mut samples = Vec::new();
    while start.elapsed() < window {
        samples.push(churn(&mut app));
        std::thread::sleep(Duration::from_millis(10));
    }
    let elapsed = start.elapsed().as_secs_f64();
    app.settle_find();
    app.settle_scan();
    assert!(
        !samples.is_empty(),
        "the churn window ran no rebuild cycle at all"
    );
    assert_eq!(
        app.listing.len(),
        settled_rows,
        "after the churn settles, the search sees the same rows as before it"
    );
    let cycles = samples.len();
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let mean = samples.iter().sum::<f64>() / cycles as f64;
    eprintln!(
        "perf_find_rebuild_churn: cycles={cycles} window={elapsed:.2}s \
         builds_per_sec={:.2} median_ms={median:.3} mean_ms={mean:.3} \
         rows={settled_rows} files=17000",
        cycles as f64 / elapsed
    );
}

// Repeated searches and the first apply after a reload, on the broad "zz"
// query (15,000 hits): one poll can ask for the same query several times, so a
// repeated `apply_filter` should not re-run the fff search, the supplement
// scan and the merge, and the first apply after a reload (which drops the
// memoized search with the invalidation, while the stale index keeps serving)
// is the leg that still recomputes. Both legs must serve exactly the cold
// first result — same count, same set of names — or the memo is answering
// from rows the uncached search would not have returned. The fixture mirrors
// `perf_search_entry_at` in perf.rs, which stays there under the size hook.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_search_memo() {
    let dir = TempDir::new().unwrap();
    for sub in 0..100 {
        let folder = dir.path().join(format!("sub{sub:03}"));
        fs::create_dir(&folder).unwrap();
        for i in 0..150 {
            fs::write(folder.join(format!("zz-{sub:03}-{i:03}.txt")), "x").unwrap();
        }
        for i in 0..25 {
            fs::write(folder.join(format!("notes-{sub:03}-{i:02}.txt")), "x").unwrap();
        }
        for i in 0..25 {
            fs::write(
                folder.join(format!(".notes-hidden-{sub:03}-{i:02}.txt")),
                "x",
            )
            .unwrap();
        }
    }
    fn sorted_names(app: &crate::app::App) -> Vec<String> {
        let mut got: Vec<String> = names(app).iter().map(|name| (*name).to_owned()).collect();
        got.sort();
        got
    }

    let mut app = app(&dir);
    app.show_hidden = true;
    app.search = TextEdit::new("zz");
    app.apply_filter();
    app.settle_find();
    app.apply_filter();
    let cold = sorted_names(&app);
    assert!(
        cold.len() >= 10_000,
        "the broad `zz` query finds the zz files: {} rows",
        cold.len()
    );

    // The same-query repeat loop: what a poll that re-filters several times
    // (a scan landing, a sort landing, the find landing) pays per repeat.
    for _ in 0..5 {
        app.apply_filter();
        black_box(app.listing.len());
    }
    let mut warm = Vec::with_capacity(20);
    for _ in 0..20 {
        let at = Instant::now();
        app.apply_filter();
        warm.push(at.elapsed().as_secs_f64() * 1e3);
        black_box(app.listing.len());
    }
    assert_eq!(
        sorted_names(&app),
        cold,
        "warm repeats serve exactly the cold set of names"
    );
    warm.sort_by(f64::total_cmp);
    eprintln!(
        "perf_search_memo warm \"zz\" 20000 files: {:.3} ms median, {:.3} ms p95 per apply_filter ({} rows)",
        warm[warm.len() / 2],
        warm[(warm.len() as f64 * 0.95) as usize],
        app.listing.len()
    );

    // The first apply after a reload: the invalidation drops the memoized
    // search (the stale index and its hit rows keep serving), so this apply
    // recomputes the search once over that index. Timed per reload cycle.
    let mut first = Vec::with_capacity(7);
    for _ in 0..7 {
        app.reload();
        let at = Instant::now();
        app.apply_filter();
        first.push(at.elapsed().as_secs_f64() * 1e3);
        black_box(app.listing.len());
        assert_eq!(
            sorted_names(&app),
            cold,
            "the first apply after a reload serves exactly the cold set of names"
        );
    }
    first.sort_by(f64::total_cmp);
    eprintln!(
        "perf_search_memo first_after_reload \"zz\" 20000 files: {:.3} ms median, {:.3} ms p95 per apply_filter ({} rows)",
        first[first.len() / 2],
        first[(first.len() as f64 * 0.95) as usize],
        app.listing.len()
    );
    app.settle_find();
    app.settle_scan();
}
