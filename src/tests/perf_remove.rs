//! Manual benchmark: submitting the Trash sheet for 20,000 files must not run the
//! removal loop on the submit.
//!
//! ```sh
//! cargo test --release perf_sheets_remove_worker -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each of the five trials select-alls a flat folder of 20,000 files, opens the trash
//! sheet and submits it through the headless runtime, timing the submit handler's
//! return against the time until the folder is empty on disk (polled from the
//! filesystem, so neither side needs a landing API the other lacks), and the frames
//! the landed reload then needs to empty the listing. On the synchronous submit the
//! return is the whole loop — resolving every id, the pairwise descendant pass and
//! 20,000 trashes — so the two numbers coincide and the closing assertion fails after
//! printing; on the worker submit the handler returns in milliseconds and the removal
//! lands behind it. That failure on the base is the defect measured, not a flake.
//!
//! The harness note from the paste bench applies: in a test build `poll` settles
//! workers at the top of the frame (as it does scans and sorts), so a frame's time
//! includes that wait by construction. The submit's return latency, timed on a bare
//! call before any frame runs, is the UI-blocking measure.

use super::helpers::*;
use rune::Tx;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const FILES: usize = 20_000;

/// A flat folder of `FILES` empty files: the batch a select-all trash submits, whose
/// per-file trash cost (a move plus its `.trashinfo`) is what froze the submit.
fn populate(dir: &Path) {
    for i in 0..FILES {
        fs::write(dir.join(format!("file{i:05}.txt")), "").unwrap();
    }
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

/// Waits until `dir` is empty on disk. The caller's clock is running, so this is the
/// total-completion leg the submit's return is measured against.
fn await_empty(dir: &Path, deadline: Instant) {
    loop {
        if count(dir) == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the trash never emptied {dir:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Guards an isolated `XDG_DATA_HOME` for the duration of the Unix benchmark so
/// `trash::delete` writes only into this benchmark's temporary directory and can never
/// touch the user's real Trash.
#[cfg(unix)]
struct TrashGuard {
    previous: Option<std::ffi::OsString>,
    root: std::path::PathBuf,
}

#[cfg(unix)]
impl TrashGuard {
    fn new(root: &Path) -> Self {
        let xdg = root.join("xdg");
        fs::create_dir_all(&xdg).unwrap();
        let previous = std::env::var_os("XDG_DATA_HOME");
        // SAFETY: manual benchmark runs with `--test-threads=1` and sets this before
        // spawning the app runtime's threads.
        unsafe { std::env::set_var("XDG_DATA_HOME", &xdg) };
        Self {
            previous,
            root: xdg,
        }
    }

    fn clear(&self) {
        let _ = fs::remove_dir_all(self.root.join("Trash"));
    }
}

#[cfg(unix)]
impl Drop for TrashGuard {
    fn drop(&mut self) {
        // SAFETY: matches `TrashGuard::new`; dropped after the runtime is dropped.
        unsafe {
            match &self.previous {
                Some(value) => std::env::set_var("XDG_DATA_HOME", value),
                None => std::env::remove_var("XDG_DATA_HOME"),
            }
        }
    }
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_sheets_remove_worker() {
    let temp = TempDir::new().unwrap();
    let work = temp.path().join("work");
    fs::create_dir_all(&work).unwrap();
    #[cfg(unix)]
    let trash = TrashGuard::new(temp.path());
    populate(&work);
    let mut app = crate::app::App::open_with(work.clone(), crate::settings::Settings::default());
    app.store = crate::config::Store::none();
    app.keybinds = crate::keybinds::Keybinds::defaults();
    app.recorders = crate::keybinds::Keybinds::recorders();
    app.inspector.set_open(app.config.inspector);
    app.views = crate::views::Views::default();
    app.rules = crate::rules::Rules::default();
    app.rule_error = None;
    app.reload();
    app.settle_scan();
    let mut rt = runtime(app);
    rt.frame(0.0);
    assert_eq!(rt.state.listing.folder_len(), FILES);

    let mut returns = Vec::new();
    let mut totals = Vec::new();
    let mut land_frames = Vec::new();
    for trial in 0..5 {
        rt.state.listing.select_all();
        rt.state.begin_trash();
        assert!(
            rt.state.sheet.is_some(),
            "the trash sheet opens for the select-all"
        );

        let at = Instant::now();
        rt.state.submit_sheet(&mut Tx::default());
        returns.push(at.elapsed().as_secs_f64() * 1e3);

        await_empty(&work, Instant::now() + Duration::from_secs(180));
        totals.push(at.elapsed().as_secs_f64() * 1e3);

        // The empty folder then lands over frames: the landing poll reloads, and the
        // reload's scan empties the listing a frame or two later.
        let mut frames = 0usize;
        while rt.state.listing.folder_len() != 0 && frames < 20 {
            rt.frame(0.05);
            frames += 1;
        }
        land_frames.push(frames as f64);
        assert_eq!(count(&work), 0, "the folder is empty on disk");
        assert_eq!(
            rt.state.listing.folder_len(),
            0,
            "the landed reload emptied the listing"
        );
        assert!(
            rt.state.sheet.is_none(),
            "success reopened no sheet: {:?}",
            rt.state.error
        );

        #[cfg(unix)]
        trash.clear();
        if trial < 4 {
            populate(&work);
            rt.state.reload();
            rt.state.settle_scan();
            assert_eq!(rt.state.listing.folder_len(), FILES);
        }
    }
    drop(rt);
    #[cfg(unix)]
    drop(trash);
    let return_ms = median_ms(returns);
    let total_ms = median_ms(totals);
    let frames_median = median_ms(land_frames);
    eprintln!(
        "perf_sheets_remove_worker trash {FILES} files: \
         submit_return_median_ms={return_ms:.3} total_completion_median_ms={total_ms:.3} \
         land_frames_median={frames_median:.0} speedup_return={:.1}x",
        total_ms / return_ms
    );

    // The submit returns without waiting for the loop: milliseconds-scale, and a small
    // fraction of the total completion time. On the synchronous submit the return is
    // the total, and this fails — after printing both numbers above.
    assert!(
        return_ms < 100.0 && return_ms * 4.0 < total_ms,
        "trash submit blocked on the removal loop: return {return_ms:.3} ms of \
         {total_ms:.3} ms total"
    );
}
