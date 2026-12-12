//! Times of the fff index build behind a recursive search, ignored by default, plus the
//! ranking fixture that pins the order a search returns.
//!
//! Run the bench with:
//!
//! ```sh
//! cargo test --release perf_find_index_git -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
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
        app.listing.len() > 0,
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
    fs::write(dir.join("other.txt"), "x").unwrap();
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
