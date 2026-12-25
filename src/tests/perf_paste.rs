//! Manual benchmark: a paste/duplicate of a 20,000-file tree must not run on the press.
//!
//! ```sh
//! cargo test --release perf_paste_worker -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Part A (the assertion): `duplicate_selection` of a flat 20,000-file folder on a bare
//! `App`, five trials against one fixture. Reports the press's return latency and the
//! total time until the copy is complete on disk (polled from the filesystem, so neither
//! side needs a landing API the other lacks). On the synchronous paste the two are the
//! same number — the press copies the tree — and the closing assertion fails after
//! printing; on the worker paste the press returns in milliseconds and the copy lands
//! behind it. That failure on the base is the bug being measured, not a flake.
//!
//! Part B (report only): the same tree pasted (copy) into another folder through the
//! headless runtime's clipboard, dispatch-to-complete with per-frame times. Note the
//! harness: in a test build `poll` settles workers at the top of the frame (as it does
//! scans and sorts), so the landing frame's time here includes that settle wait by
//! construction. Part A's bare-press return latency is the UI-blocking measure; Part B
//! proves the runtime paste completes end to end.

use super::helpers::*;
use crate::keybinds::Action;
use rune::{Key, Tx};
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const FILES: usize = 20_000;

/// A flat folder of `FILES` empty files: `copy_entry`'s per-file cost (create, copy,
/// permissions, timestamps) is what froze the press, at a file count a folder scan
/// already handles on a worker.
fn tree(parent: &Path) -> PathBuf {
    let tree = parent.join("tree");
    fs::create_dir(&tree).unwrap();
    for i in 0..FILES {
        fs::write(tree.join(format!("file{i:05}.txt")), "").unwrap();
    }
    tree
}

fn count(dir: &Path) -> usize {
    fs::read_dir(dir).map(|read| read.count()).unwrap_or(0)
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    black_box(median);
    median
}

/// Waits until `dest` holds the tree's files, then a short stability window so the
/// worker's trailing metadata stamps on the last files have landed before the caller
/// reuses or removes the destination. Returns nothing; the caller's clock is running.
fn await_tree(dest: &Path, deadline: Instant) {
    loop {
        if count(dest) == FILES {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the copy never completed in {dest:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(25));
    assert_eq!(count(dest), FILES, "the completed copy lost a file");
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_paste_worker() {
    // Part A: duplicate of the 20k-file tree, press return vs. total completion.
    let dir = TempDir::new().unwrap();
    let source = tree(dir.path());
    black_box(source);
    let mut rt = runtime(app(&dir));
    rt.frame(0.0);
    rt.state.select_id("f:tree");

    let mut returns = Vec::new();
    let mut totals = Vec::new();
    for _ in 0..5 {
        let dest = dir.path().join("tree copy");
        let at = Instant::now();
        rt.state.duplicate_selection();
        returns.push(at.elapsed().as_secs_f64() * 1e3);

        await_tree(&dest, Instant::now() + Duration::from_secs(180));
        totals.push(at.elapsed().as_secs_f64() * 1e3);

        // Land the transfer (a frame settles it in a test build; on the base the copy
        // already finished and this settles the scan its landing started), then clear
        // the copy and choose the source again for the next trial.
        rt.frame(0.05);
        rt.state.settle_scan();
        fs::remove_dir_all(&dest).unwrap();
        rt.state.select_id("f:tree");
    }
    let return_ms = median_ms(returns);
    let total_ms = median_ms(totals);
    eprintln!(
        "perf_paste_worker duplicate {FILES} files: press_return_median_ms={return_ms:.3} \
         total_completion_median_ms={total_ms:.3} speedup_return={:.1}x",
        total_ms / return_ms
    );

    // Part B: paste (copy) of the same tree through the runtime clipboard.
    let dir = TempDir::new().unwrap();
    let source = tree(dir.path());
    let alpha = dir.path().join("alpha");
    fs::create_dir(&alpha).unwrap();
    black_box(source);
    let mut app = app(&dir);
    app.select_id("f:tree");
    app.copy_selection(false, &mut Tx::default());
    let mut rt = runtime(app);
    rt.frame(0.0);
    rt.state.navigate(alpha.clone());
    rt.state.settle_scan();

    let dest = alpha.join("tree");
    let at = Instant::now();
    action_key(&mut rt, Action::Paste, Key::Command('v'));
    let mut max_frame_ms = 0.0f64;
    let mut frames = 0usize;
    loop {
        let frame_at = Instant::now();
        rt.frame(0.05);
        max_frame_ms = max_frame_ms.max(frame_at.elapsed().as_secs_f64() * 1e3);
        frames += 1;
        if count(&dest) == FILES {
            break;
        }
        assert!(
            at.elapsed() < Duration::from_secs(180),
            "the paste never completed"
        );
    }
    // The worker's last metadata stamps trail the file count by microseconds; give the
    // landing frame its moment before asserting the tree is whole.
    std::thread::sleep(Duration::from_millis(25));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    rt.state.settle_scan();
    let paste_total_ms = at.elapsed().as_secs_f64() * 1e3;
    eprintln!(
        "perf_paste_worker paste-runtime {FILES} files: total_ms={paste_total_ms:.3} \
         max_frame_ms={max_frame_ms:.3} frames={frames} dest_files={}",
        count(&dest)
    );
    assert_eq!(count(&dest), FILES, "the pasted tree is whole");

    // The press (Part A) returns without waiting for the transfer: milliseconds-scale,
    // and a small fraction of the total completion time. On the synchronous paste the
    // return latency is the total, and this fails — after printing both numbers above.
    assert!(
        return_ms < 100.0 && return_ms * 4.0 < total_ms,
        "duplicate press blocked on the transfer: return {return_ms:.3} ms of {total_ms:.3} ms total"
    );
}
