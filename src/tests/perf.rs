//! Frame-time benchmarks for scrolling, ignored by default. They drive the real Rune runtime
//! headlessly, so they cover the app's poll, its view build, and Rune's layout and paint.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_ -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::App;
use rune::text::TextSystem;
use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit, WheelEvent};
use std::collections::HashSet;
use std::hint::black_box;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Report {
    label: String,
    median: f64,
    p95: f64,
    mean: f64,
    rows: usize,
}

// Times whole frames around `each`, after warm-up frames that run the same action so the list
// is already moving when the sample starts.
fn measure(
    label: &str,
    rt: &mut Runtime<App>,
    frames: usize,
    mut each: impl FnMut(&mut Runtime<App>),
) -> Report {
    for _ in 0..20 {
        each(rt);
        rt.frame(1.0 / 60.0);
    }
    let mut samples = Vec::with_capacity(frames);
    for _ in 0..frames {
        each(rt);
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        samples.push(at.elapsed());
    }
    let mut ms: Vec<f64> = samples
        .iter()
        .map(|d: &Duration| d.as_secs_f64() * 1e3)
        .collect();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Report {
        label: label.to_owned(),
        median: ms[ms.len() / 2],
        p95: ms[(ms.len() as f64 * 0.95) as usize],
        mean: ms.iter().sum::<f64>() / ms.len() as f64,
        rows: rt
            .elements()
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("f:")))
            .count(),
    }
}

fn print(reports: &[Report]) {
    println!(
        "\n{:<34} {:>9} {:>9} {:>9} {:>9} {:>7}",
        "scenario", "median ms", "p95 ms", "mean ms", "fps", "rows"
    );
    for r in reports {
        println!(
            "{:<34} {:>9.2} {:>9.2} {:>9.2} {:>9.0} {:>7}",
            r.label,
            r.median,
            r.p95,
            r.mean,
            1000.0 / r.mean,
            r.rows
        );
    }
    println!();
}

fn list_runtime(count: usize) -> (TempDir, Runtime<App>) {
    let dir = long_folder(count);
    let mut rt = runtime(app(&dir));
    rt.state.config.scroll_inertia = true;
    rt.state.config.overscroll = true;
    rt.frame(0.0);
    (dir, rt)
}

fn grid_runtime(count: usize) -> (TempDir, Runtime<App>) {
    let (dir, mut rt) = list_runtime(count);
    rt.state.toggle_layout();
    rt.frame(0.0);
    (dir, rt)
}

fn sized(app: App, size: (f32, f32), scale: f32) -> Runtime<App> {
    let text = TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let mut rt = Runtime::with_text(app, crate::ui::view, size, Env::new(true, scale), text);
    rt.on_key = Some(crate::app::on_key);
    rt.poll = Some(crate::app::poll);
    rt
}

fn wheel(rt: &mut Runtime<App>) {
    let (x, y) = rt.find("files-table").expect("the list is on screen");
    for _ in 0..4 {
        rt.wheel_event(WheelEvent::new(0.0, -9.0).precise(true).at(x, y));
    }
}

#[test]
#[ignore]
fn perf_scroll() {
    let mut reports = Vec::new();
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        reports.push(measure(&format!("list {count} idle"), &mut rt, 120, |_| {}));
        reports.push(measure(&format!("list {count} wheel"), &mut rt, 120, wheel));
        let (_dir, mut rt) = grid_runtime(count);
        reports.push(measure(&format!("grid {count} idle"), &mut rt, 120, |_| {}));
        reports.push(measure(&format!("grid {count} wheel"), &mut rt, 120, wheel));
    }
    print(&reports);
}

// A frame that rebuilds the view without scrolling; it isolates the per-commit cost of the
// whole entry list from the per-frame cost of the window.
#[test]
#[ignore]
fn perf_forced_commit() {
    let mut reports = Vec::new();
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        reports.push(measure(
            &format!("list {count} commit"),
            &mut rt,
            120,
            Runtime::invalidate,
        ));
        let (_dir, mut rt) = grid_runtime(count);
        reports.push(measure(
            &format!("grid {count} commit"),
            &mut rt,
            120,
            Runtime::invalidate,
        ));
    }
    print(&reports);
}

// Where the filter's milliseconds go: the rules check on every row, the visible list, the set of
// ids the selection is pruned against, and the name match a query and typeahead both do.
#[test]
#[ignore]
fn perf_filter_parts() {
    let (_dir, rt) = list_runtime(20_000);
    let app = &rt.state;
    let rows = app.listing.folder_len();
    let shown = app.listing.len();
    let time = |label: &str, mut each: Box<dyn FnMut()>| {
        each();
        let at = Instant::now();
        for _ in 0..20 {
            each();
        }
        println!(
            "{label:<28} {rows:>6} rows: {:.3} ms",
            at.elapsed().as_secs_f64() * 1e3 / 20.0
        );
    };
    time(
        "rules check per row",
        Box::new(|| {
            black_box(
                (0..shown)
                    .filter_map(|i| app.listing.row(i))
                    .filter(|entry| app.entry_hidden(entry))
                    .count(),
            );
        }),
    );
    time(
        "visible list",
        Box::new(|| {
            black_box((0..shown).collect::<Vec<usize>>());
        }),
    );
    time(
        "one id against visible",
        Box::new(|| {
            black_box((0..shown).any(|i| app.listing.row_id(i) == Some("f:missing")));
        }),
    );
    time(
        "set of every visible id",
        Box::new(|| {
            black_box(
                (0..shown)
                    .filter_map(|i| app.listing.row_id(i))
                    .collect::<HashSet<&str>>(),
            );
        }),
    );
    time(
        "name lowercase (the old way)",
        Box::new(|| {
            black_box(
                (0..shown)
                    .filter_map(|i| app.listing.row(i))
                    .filter(|entry| entry.name.to_lowercase().starts_with('m'))
                    .count(),
            );
        }),
    );
    time(
        "name folded (what runs)",
        Box::new(|| {
            black_box(
                (0..shown)
                    .filter_map(|i| app.listing.row(i))
                    .filter(|entry| {
                        entry
                            .name
                            .as_bytes()
                            .first()
                            .is_some_and(|b| b.eq_ignore_ascii_case(&b'm'))
                    })
                    .count(),
            );
        }),
    );
}

// Typing in the search field filters the whole folder on every keystroke, so the frame that
// takes the key pays for every row rather than for the window on screen. Typeahead does the same
// walk for its first letter. This times the app's half of that, without Rune's layout.
#[test]
#[ignore]
fn perf_typing() {
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        for query in ["", "z", "zz", "zzz"] {
            rt.state.search = TextEdit::new(query);
            rt.state.apply_filter();
            let at = Instant::now();
            for _ in 0..20 {
                rt.state.apply_filter();
            }
            println!(
                "apply_filter {count:>6} `{query}`: {:.3} ms",
                at.elapsed().as_secs_f64() * 1e3 / 20.0
            );
        }
        rt.state.search = TextEdit::new("");
        rt.state.apply_filter();
    }
}

#[test]
#[ignore]
fn perf_phrase_count() {
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        rt.frame(0.0);
        let at = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(rt.state.phrase_for_count());
        }
        println!(
            "phrase_for_count {count}: {:.3} ms",
            at.elapsed().as_secs_f64() * 1e3 / 100.0
        );
    }
}

// Rune lays out in points, so a bigger window means more rows in the window and more painting;
// the device scale alone only changes the pixel size of the same points. These run headlessly,
// so they time the view build, layout and paint encoding, not the GPU's rasterizing.
#[test]
#[ignore]
fn perf_resolution() {
    let dir = long_folder(20_000);
    let sizes = [
        (800.0, 600.0, 2.0),
        (1180.0, 760.0, 2.0),
        (1920.0, 1080.0, 1.0),
        (1920.0, 1080.0, 2.0),
        (2560.0, 1440.0, 1.0),
        (3840.0, 2160.0, 1.0),
    ];
    let mut reports = Vec::new();
    for (w, h, scale) in sizes {
        let mut rt = sized(app(&dir), (w, h), scale);
        rt.state.config.scroll_inertia = true;
        rt.state.config.overscroll = true;
        rt.frame(0.0);
        reports.push(measure(
            &format!("list {w}x{h}@{scale}x wheel"),
            &mut rt,
            120,
            wheel,
        ));
        let mut rt = sized(app(&dir), (w, h), scale);
        rt.state.config.scroll_inertia = true;
        rt.state.toggle_layout();
        rt.frame(0.0);
        reports.push(measure(
            &format!("grid {w}x{h}@{scale}x wheel"),
            &mut rt,
            120,
            wheel,
        ));
    }
    print(&reports);
}

// The coast is the most common scroll frame: mostly no input, the offset moves and the virtual
// window slides. A wheel lands every sixth frame so the list keeps moving through the sample.
#[test]
#[ignore]
fn perf_coast() {
    let mut reports = Vec::new();
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        let tick = std::cell::Cell::new(0usize);
        reports.push(measure(
            &format!("list {count} coast"),
            &mut rt,
            150,
            |rt| {
                if tick.get().is_multiple_of(6) {
                    wheel(rt);
                }
                tick.set(tick.get() + 1);
            },
        ));
    }
    print(&reports);
}

// Typeahead: the letters of a name, matched against every row of the folder in the frame that
// takes the key. `rt.key` queues the event, so the frame after it is the one that pays. A match
// also selects the row and reads its preview, which is why the whole frame is timed.
#[test]
#[ignore]
fn perf_typeahead() {
    let (_dir, mut rt) = list_runtime(20_000);
    rt.frame(0.0);
    for letter in ["m", "f"] {
        for _ in 0..10 {
            rt.key(KeyEvent {
                key: Key::Text(letter.into()),
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
            rt.state.clear_typeahead();
        }
        let mut samples = Vec::new();
        for _ in 0..40 {
            rt.key(KeyEvent {
                key: Key::Text(letter.into()),
                mods: Mods::default(),
            });
            rt.state.clear_typeahead();
            let at = Instant::now();
            rt.frame(1.0 / 60.0);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "typeahead `{letter}` 20000: {:.2} ms for the frame that takes the key",
            samples[samples.len() / 2]
        );
    }
}

// The supplement enumeration on the first search beside a ready index: fff's walker never
// visits hidden names, so the first `find` after the index lands enumerates every path below
// the folder synchronously in that keystroke's frame, then caches the paths and matches them
// in memory. Each cold rep rebuilds the app (fixture and index settle stay outside the timed
// region) so the timed first `find` pays the enumeration; the warm reps re-run the same
// `apply_filter` against the cached supplement.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_supplement_walk() {
    let dir = TempDir::new().unwrap();
    for sub in 0..100 {
        let folder = dir.path().join(format!("sub{sub:03}"));
        std::fs::create_dir(&folder).unwrap();
        for i in 0..150 {
            std::fs::write(folder.join(format!("zz-{sub:03}-{i:03}.txt")), "x").unwrap();
        }
        for i in 0..20 {
            std::fs::write(folder.join(format!("notes-{sub:03}-{i:02}.txt")), "x").unwrap();
        }
        for i in 0..25 {
            std::fs::write(
                folder.join(format!(".notes-hidden-{sub:03}-{i:02}.txt")),
                "x",
            )
            .unwrap();
        }
    }
    let deep = dir.path().join("sub000").join("nested").join("inner");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("notes-deep.txt"), "x").unwrap();
    #[cfg(unix)]
    {
        let first = dir.path().join("sub000");
        std::os::unix::fs::symlink(first.join("notes-000-00.txt"), first.join("notes-link.txt"))
            .unwrap();
        std::os::unix::fs::symlink(first.join("missing.txt"), first.join("notes-dangling.txt"))
            .unwrap();
        std::os::unix::fs::symlink(dir.path().join("sub001"), first.join("notes-dir-link"))
            .unwrap();
    }
    // Unsorted (relative, name, path) triples: names alone would miss a row landing in the
    // wrong folder, under the wrong path, or in a different order on a later find.
    let triples = |app: &App| -> Vec<(Option<String>, String, std::path::PathBuf)> {
        (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .map(|entry| {
                (
                    entry.relative.clone(),
                    entry.name.clone(),
                    entry.path.clone(),
                )
            })
            .collect()
    };
    let deep_relative = format!(
        "sub000{}nested{}inner",
        std::path::MAIN_SEPARATOR,
        std::path::MAIN_SEPARATOR
    );
    let mut expected: Option<Vec<(Option<String>, String, std::path::PathBuf)>> = None;
    let mut cold = Vec::with_capacity(5);
    let mut settled = None;
    for _ in 0..5 {
        let mut app = app(&dir);
        app.show_hidden = true;
        app.search = TextEdit::new("notes");
        app.apply_filter();
        app.settle_find();
        let at = Instant::now();
        app.apply_filter();
        cold.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(app.listing.len());
        let got = triples(&app);
        match &expected {
            None => {
                assert!(
                    !got.is_empty(),
                    "the first find beside the index finds the notes files"
                );
                assert!(
                    got.iter().any(|(relative, name, _)| {
                        relative.as_deref() == Some(deep_relative.as_str())
                            && name == "notes-deep.txt"
                    }),
                    "the sub-subfolder entry is found under its nested folder"
                );
                expected = Some(got);
            }
            Some(want) => assert_eq!(&got, want, "every cold first find sees the same rows"),
        }
        settled = Some(app);
    }
    let mut settled = settled.unwrap();
    let mut warm = Vec::with_capacity(20);
    for _ in 0..20 {
        let at = Instant::now();
        settled.apply_filter();
        warm.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(settled.listing.len());
    }
    let got = triples(&settled);
    assert_eq!(
        Some(&got),
        expected.as_ref(),
        "the warm cached find sees the same rows as the cold enumeration"
    );
    cold.sort_by(f64::total_cmp);
    warm.sort_by(f64::total_cmp);
    eprintln!(
        "perf_supplement_walk cold first find (~19600 paths): {:.3} ms median",
        cold[cold.len() / 2]
    );
    eprintln!(
        "perf_supplement_walk warm cached find: {:.3} ms median ({} rows)",
        warm[warm.len() / 2],
        settled.listing.len()
    );
}
