//! Startup benchmarks, ignored by default. They time the once-per-launch checks that run
//! before the first frame: whether the saved folder is gone, loading the sidebar places
//! from a missing file (so every home-anchored builtin resolves its folder), reading the
//! keybinds from an empty document over the defaults, and a frame poll whose terminal pane
//! is closed with no shell behind it. The font walk `spec()` used to start at launch is
//! timed in rune-tty's own `perf_fonts_startup` test binary instead, so its process-wide
//! generation cannot be landed by another test first.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_session_stats -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_places_load -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_keybinds_read -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_stall_log_write -- --ignored --nocapture --test-threads=1
//! cargo test --release perf_closed_pane_poll -- --ignored --nocapture --test-threads=1
//! ```

use crate::keybinds::Action;
use crate::places::{Places, Section};
use crate::session::Session;
use kdl::KdlDocument;
use std::hint::black_box;
use std::time::Instant;

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// The saved-folder check at startup: the folder is gone, and startup already knows it
// (`Some(false)` below, the answer its own check paid for). The timed `dropped_folder`
// loop is compared against one `is_dir` per call -- the single stat that answer cost --
// so the gap is the re-stat the check pays on top of knowing.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_session_stats() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    let mut session = Session::at(dir.path().join(crate::session::FILE));
    session.remember(&gone);
    let loaded = Session::at(dir.path().join(crate::session::FILE));
    assert_eq!(
        loaded.dropped_folder(dir.path(), Some(false)),
        Some(gone.as_path()),
        "the saved folder is gone and the opened one is not it"
    );
    assert!(
        !crate::vfs::is_dir(&gone),
        "the saved folder really is gone"
    );
    for _ in 0..CALLS {
        black_box(loaded.dropped_folder(dir.path(), Some(false)));
        black_box(crate::vfs::is_dir(&gone));
    }
    let mut dropped = Vec::with_capacity(21);
    let mut baseline = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(loaded.dropped_folder(dir.path(), Some(false)));
        }
        dropped.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(crate::vfs::is_dir(&gone));
        }
        baseline.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let dropped_ms = median_ms(&mut dropped);
    let baseline_ms = median_ms(&mut baseline);
    eprintln!(
        "perf_session_stats dropped_folder: median {dropped_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); is_dir baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        dropped_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64
    );
}

// Loading the places from a missing file adopts every builtin, and each home-anchored one
// (Home plus the four under-home folders) resolves the home folder for its path. The timed
// loop is the whole load, so the median is what the repeated home resolution costs inside it.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_places_load() {
    const CALLS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join(crate::places::FILE);
    let first = Places::at(missing.clone());
    match crate::app::home_dir() {
        Some(home) => assert_eq!(
            first.get("home").map(|place| place.path.as_path()),
            Some(home.as_path()),
            "a missing places file still adopts the home builtin at the home folder"
        ),
        None => assert!(
            first.get("home").is_none(),
            "with no home folder there is no home builtin to adopt"
        ),
    }
    assert!(
        !first.places(Section::Locations).is_empty(),
        "the location builtins adopt even from a missing file"
    );
    for _ in 0..100 {
        black_box(
            Places::at(missing.clone())
                .places(Section::Favourites)
                .len(),
        );
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(
                Places::at(missing.clone())
                    .places(Section::Favourites)
                    .len(),
            );
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_places_load Places::at(missing): median {median:.3} ms per {CALLS} loads \
         ({:.0} ns/load)",
        median * 1e6 / CALLS as f64
    );
}

// Reading the keybinds from an empty document applies no entries over the defaults, so its
// cost beyond `defaults()` is the document parse, the conflict scan, and any render the load
// pays twice. The timed loop is that read against the `defaults()` baseline, so the gap
// between the medians is the second render plus the scan.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_keybinds_read() {
    const CALLS: usize = 1_000;
    let empty_doc = KdlDocument::new();
    let read = actions_kdl::keybinds::read::<Action>(Some(&empty_doc));
    let defaults = actions::Keybinds::<Action>::defaults();
    assert_eq!(
        read.chord(Action::Rename),
        defaults.chord(Action::Rename),
        "an empty document leaves the default chords alone"
    );
    assert_eq!(
        read.accelerator(Action::Rename),
        defaults.accelerator(Action::Rename),
        "and the read binds are rendered like the defaults"
    );
    for _ in 0..CALLS {
        black_box(actions_kdl::keybinds::read::<Action>(Some(&empty_doc)));
        black_box(actions::Keybinds::<Action>::defaults());
    }
    let mut reads = Vec::with_capacity(21);
    let mut baselines = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(actions_kdl::keybinds::read::<Action>(Some(&empty_doc)));
        }
        reads.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            black_box(actions::Keybinds::<Action>::defaults());
        }
        baselines.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let read_ms = median_ms(&mut reads);
    let baseline_ms = median_ms(&mut baselines);
    eprintln!(
        "perf_keybinds_read read(empty): median {read_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); defaults baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); gap: {:.0} ns/call",
        read_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64,
        (read_ms - baseline_ms) * 1e6 / CALLS as f64
    );
}

// The stall log's append, as `stall::write` runs it inline on the frame thread: make the
// config folder, open the log appending, write one line. `write` itself cannot be timed here
// — under `cfg(test)` it short-circuits to a thread-local vec — so the timed sequences replay
// its file work against a temp folder: the full sequence against the open-append alone, which
// is all that remains once the folder's creation is dropped (setup already made it) and the
// append runs on the watchdog thread. The gap is what a slow first frame paid before its
// first paint.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_stall_log_write() {
    use std::io::Write as _;
    use std::path::Path;

    const CALLS: usize = 1_000;
    const LINE: &str =
        "2026-11-20 01:09:03Z no frame finished for 0.3 s while showing /home/reader";
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    // The sequence a slow frame pays today, the folder's creation included.
    let with_create = |dir: &Path, line: &str| {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("sheath.log"))
        {
            black_box(writeln!(file, "{line}"));
        }
    };
    // The same append without making the folder again.
    let open_append = |dir: &Path, line: &str| {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("sheath.log"))
        {
            black_box(writeln!(file, "{line}"));
        }
    };
    for _ in 0..100 {
        with_create(&config, LINE);
        open_append(&config, LINE);
    }
    assert!(
        std::fs::metadata(config.join("sheath.log")).is_ok_and(|meta| meta.len() > 0),
        "the timed sequences really append to the log"
    );
    let mut created = Vec::with_capacity(21);
    let mut baseline = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            with_create(&config, LINE);
        }
        created.push(at.elapsed().as_secs_f64() * 1e3);
        let at = Instant::now();
        for _ in 0..CALLS {
            open_append(&config, LINE);
        }
        baseline.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let created_ms = median_ms(&mut created);
    let baseline_ms = median_ms(&mut baseline);
    eprintln!(
        "perf_stall_log_write create+open+append: median {created_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call); open-append baseline: median {baseline_ms:.3} ms per {CALLS} calls \
         ({:.0} ns/call)",
        created_ms * 1e6 / CALLS as f64,
        baseline_ms * 1e6 / CALLS as f64
    );
}

// A frame poll with the terminal pane closed and no shell behind it. The timed loop is the
// whole `App::poll`, which ends in `poll_terminal`: before the closed-pane gate that step
// measures the mono font, takes the theme and drains the (absent) shell on every poll, so
// the median is what the gate removes from an idle window's poll. A collapsed pane with a
// running shell is a different state — its drain still runs — and is not this bench's
// closed-and-no-session setup.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_closed_pane_poll() {
    use rune::Tx;

    const CALLS: usize = 500;
    let dir = super::helpers::fixture();
    let mut app = super::helpers::app(&dir);
    assert!(
        !app.term.is_open() && !app.term.has_session(),
        "the bench needs a closed pane with no shell behind it"
    );
    let mut clock = 0.0;
    let mut poll_once = |app: &mut crate::app::App| {
        let mut tx = Tx::default();
        black_box(crate::app::poll(app, clock, &mut tx));
        clock += 1.0 / 60.0;
    };
    for _ in 0..200 {
        poll_once(&mut app);
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        for _ in 0..CALLS {
            poll_once(&mut app);
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    assert!(
        !app.term.is_open() && !app.term.has_session(),
        "polling a closed pane must not open one or start a shell"
    );
    let median = median_ms(&mut samples);
    eprintln!(
        "perf_closed_pane_poll App::poll closed pane: median {median:.3} ms per {CALLS} polls \
         ({:.0} ns/poll)",
        median * 1e6 / CALLS as f64
    );
}
