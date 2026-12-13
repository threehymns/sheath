//! Frame-time benchmarks for the picker's answer and completion, ignored by default.
//! They live apart from `perf.rs`, which outgrew the pre-commit token limit.
//!
//! ```sh
//! cargo test --release perf_pick_answer_frame perf_pick_completion_broad -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::App;
use crate::app::pick::{Mode, Pick, Request};
use std::hint::black_box;
use std::time::Instant;

fn request(mode: Mode, multiple: bool) -> Request {
    Request {
        mode,
        multiple,
        modal: true,
        print0: false,
        name: String::new(),
        name_bytes: None,
        filters: Vec::new(),
        filter_current: None,
        filter_out: None,
        accept_label: None,
        start: None,
        title: None,
        parent_window: None,
        choices: Vec::new(),
    }
}

// One frame of the picker's footer work: the poll's name sync, the answer the footer
// counts, and the would-enter question. Median of 15 samples of 100 frames.
fn frame_median_ms(app: &mut App) -> f64 {
    for _ in 0..5 {
        black_box(app.sync_pick_name());
        black_box(app.pick_answer().len());
        black_box(app.pick_would_enter());
    }
    let mut samples = Vec::with_capacity(15);
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..100 {
            black_box(app.sync_pick_name());
            black_box(app.pick_answer().len());
            black_box(app.pick_would_enter());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn report(label: &str, ms: f64) {
    println!(
        "pick frame {label:<34} {ms:.3} ms/100 frames ({:.3} ms/frame)",
        ms / 100.0
    );
}

// The per-frame answer work over a 20,000-file folder: an untyped multi-select whose
// field mirrors every chosen name, a typed name, and a Save typed through a link's
// `..`. Assertions pin each scenario's answer before timing, so a faster path has
// to answer the same.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_answer_frame() {
    let dir = long_folder(20_000);

    let mut multi = app(&dir);
    multi.pick = Some(Pick::new(&request(Mode::Open, true)));
    multi.select_all();
    multi.sync_pick_name();
    assert_eq!(multi.pick_answer().len(), 20_000, "every file chosen");
    assert!(!multi.pick_would_enter(), "the mirror list names no folder");
    report(
        "open multi untyped, 20000 rows",
        frame_median_ms(&mut multi),
    );

    let mut single = app(&dir);
    single.pick = Some(Pick::new(&request(Mode::Open, false)));
    single.pick_name().text = "file19999.txt".to_owned();
    single.pick_name().mark_edited();
    assert_eq!(single.pick_answer(), [dir.path().join("file19999.txt")]);
    assert!(!single.pick_would_enter());
    report("open typed file19999.txt", frame_median_ms(&mut single));

    #[cfg(unix)]
    {
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(dir.path().join("notes"), "x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join("link")).unwrap();
        let mut saved = app(&dir);
        saved.pick = Some(Pick::new(&request(Mode::Save, false)));
        saved.pick_name().text = "link/../notes".to_owned();
        saved.pick_name().mark_edited();
        let notes = std::fs::canonicalize(dir.path()).unwrap().join("notes");
        assert_eq!(
            saved.pick_answer(),
            [notes],
            "`link/../notes` walks out of the folder the link points at"
        );
        assert!(!saved.pick_would_enter());
        report("save typed link/../notes", frame_median_ms(&mut saved));
    }
}

fn suggestion_texts(app: &App) -> Vec<String> {
    app.pick
        .as_ref()
        .expect("a picker field")
        .suggestions
        .iter()
        .map(|suggestion| suggestion.text.clone())
        .collect()
}

// Typing a broad prefix one letter at a time in a 20,000-file folder: every step
// matches every name, so the panel's top eight are the same at each prefix, pinned
// in order. The timed sync is one keystroke's rebuild.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_completion_broad() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&request(Mode::Open, false)));
    let expected: Vec<String> = (0..8).map(|i| format!("file{i:02}.txt")).collect();
    let prefixes = ["f", "fi", "fil", "file"];
    let keystroke = |app: &mut App, prefix: &str, samples: &mut Vec<f64>| {
        app.pick_name().text = prefix.to_owned();
        app.begin_pick_suggestions();
        let at = Instant::now();
        black_box(app.sync_pick_suggestions());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(
            suggestion_texts(app),
            expected,
            "the top eight `{prefix}` completes to, in panel order"
        );
    };
    let mut warm = Vec::new();
    for prefix in prefixes {
        keystroke(&mut app, prefix, &mut warm);
    }
    let mut samples = Vec::with_capacity(20);
    for _ in 0..5 {
        for prefix in prefixes {
            keystroke(&mut app, prefix, &mut samples);
        }
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "pick completion broad f/fi/fil/file, 20000 rows: {:.3} ms/keystroke (median of {})",
        samples[samples.len() / 2],
        samples.len()
    );
}
