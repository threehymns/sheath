//! Frame-time benchmarks for scrolling, ignored by default. They drive the real Rune runtime
//! headlessly, so they cover the app's poll, its view build, and Rune's layout and paint.
//!
//! Run with:
//!
//! ```sh
//! cargo test --release perf_ -- --ignored --nocapture --test-threads=1
//! ```

use super::helpers::*;
use crate::app::pick::{Mode, Pick, Request};
use crate::app::{App, Entry, Found, GRID_PAD, Listing, TILE_GAP, TILE_WIDTH};
use crate::places::Places;
use crate::rules::Rules;
use rune::text::TextSystem;
use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit, WheelEvent};
use rune_kit::SortDir;
use std::collections::HashSet;
use std::hint::black_box;
use std::path::PathBuf;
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

// `Listing::apply` rebuilds the shown rows on every scan landing and every search keystroke.
// An entry rule with a `path=` pattern makes each row's hidden check walk the matchers, so
// this isolates that pass (and its recount) from the rest of `apply_filter`.
#[test]
#[ignore]
fn perf_listing_apply() {
    let make_rows = || -> Vec<Entry> {
        (0..20_000)
            .map(|i| Entry::fixture(&format!("file{i:05}.txt"), false))
            .collect()
    };
    // Fixture paths are the bare names, so the pattern names them directly; a `~/file*`
    // pattern would match none of them and the ruled arm would time non-matching rows.
    let doc: kdl::KdlDocument =
        "entry-rule \"bench\" {\n    match path=\"file*\"\n    hidden #true\n}\n"
            .parse()
            .expect("the bench rule parses");
    let ruled = Rules::parse(&doc).expect("the bench rule parses");
    let none = Rules::default();
    // 100 extension rules that set no hidden word, ahead of the deciding path rule:
    // a row pass that runs every rule's matchers pays for all 101 per row.
    let mut many_text = String::new();
    for i in 0..100 {
        many_text.push_str(&format!(
            "entry-rule \"ext{i}\" {{\n    match extension=\"ext{i}\"\n}}\n"
        ));
    }
    many_text.push_str("entry-rule \"bench\" {\n    match path=\"file*\"\n    hidden #true\n}\n");
    let many_doc: kdl::KdlDocument = many_text.parse().expect("the many-rules bench parses");
    let many = Rules::parse(&many_doc).expect("the many-rules bench parses");
    for (label, rules, expected) in [
        ("entry path-rule", &ruled, 0usize),
        ("no rules", &none, 20_000),
        ("many rules", &many, 0usize),
    ] {
        let mut listing = Listing::default();
        listing.adopt(make_rows());
        listing.apply("", None, rules, false);
        assert_eq!(
            listing.len(),
            expected,
            "perf_listing_apply {label}: the bench rule must match every fixture row \
             before its cost is timed"
        );
        assert_eq!(
            listing.total(),
            expected,
            "perf_listing_apply {label}: the unhidden count must match the shown rows \
             before the recount cost is timed"
        );
        for _ in 0..3 {
            listing.apply("", None, rules, false);
        }
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let at = Instant::now();
            listing.apply("", None, rules, false);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        println!(
            "perf_listing_apply {label:<16} median {median:.3} ms mean {mean:.3} ms \
             rows={} total={}",
            listing.len(),
            black_box(listing.total())
        );
    }
    // Between search keystrokes the parked folder is the same 20,000 rows under the
    // same rules, beside the 5,000 rows the search shows: this arm times the parked
    // count's recount (or its absence) on each keystroke's `apply`.
    let make_found = || -> Found {
        Found {
            entries: (0..5_000)
                .map(|i| Entry::fixture(&format!("found{i:05}.txt"), false))
                .collect(),
            truncated: false,
        }
    };
    let mut listing = Listing::default();
    listing.adopt(make_rows());
    listing.apply("found", Some(make_found()), &ruled, false);
    assert_eq!(
        listing.len(),
        5_000,
        "perf_listing_apply searching: the found rows must show before timing"
    );
    assert_eq!(
        listing.total(),
        0,
        "perf_listing_apply searching: the parked file* rows are all ruled hidden"
    );
    for _ in 0..3 {
        listing.apply("found", Some(make_found()), &ruled, false);
    }
    let mut samples = Vec::with_capacity(20);
    for _ in 0..20 {
        let found = make_found();
        let at = Instant::now();
        listing.apply("found", Some(found), &ruled, false);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    println!(
        "perf_listing_apply {:<16} median {median:.3} ms mean {mean:.3} ms rows={} total={}",
        "searching",
        listing.len(),
        black_box(listing.total())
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
        rt.frame(0.0);
        reports.push(measure(
            &format!("list {w}x{h}@{scale}x wheel"),
            &mut rt,
            120,
            wheel,
        ));
        let mut rt = sized(app(&dir), (w, h), scale);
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

// Recursive search on every keystroke: the fff index and supplement are warm (via
// `settle_find`), then the query types forward n -> no -> not -> note, so each keystroke
// re-finds largely the same paths. Before the fix every hit on both the ranked and the
// supplement path paid an `Entry::at` stat per keystroke; after it, surviving hits clone
// the row cached for the search session. The warm repeats must serve exactly the cold
// first result for the same query — same count, same set of names — or the cache is
// answering from rows the uncached search would not have returned.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_search_entry_at() {
    let dir = TempDir::new().unwrap();
    for sub in 0..100 {
        let folder = dir.path().join(format!("sub{sub:03}"));
        std::fs::create_dir(&folder).unwrap();
        for i in 0..150 {
            std::fs::write(folder.join(format!("zz-{sub:03}-{i:03}.txt")), "x").unwrap();
        }
        for i in 0..25 {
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
    let sorted_names = |app: &App| {
        let mut got: Vec<String> = names(app).iter().map(|name| (*name).to_owned()).collect();
        got.sort();
        got
    };
    let mut app = app(&dir);
    app.show_hidden = true;
    for query in ["n", "no", "not", "note"] {
        app.search = TextEdit::new(query);
        app.apply_filter();
        app.settle_find();
        let cold = sorted_names(&app);
        assert!(!cold.is_empty(), "typing `{query}` finds the notes files");
        for _ in 0..5 {
            app.apply_filter();
            std::hint::black_box(app.listing.len());
        }
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let at = Instant::now();
            app.apply_filter();
            samples.push(at.elapsed().as_secs_f64() * 1e3);
            std::hint::black_box(app.listing.len());
        }
        let warm = sorted_names(&app);
        assert_eq!(
            warm.len(),
            cold.len(),
            "warm `{query}` serves the cold count from cache"
        );
        assert_eq!(
            warm, cold,
            "warm `{query}` serves the cold set of names from cache"
        );
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "perf_search_entry_at `{query}` 20000 files: {:.3} ms median, {:.3} ms p95 per apply_filter ({} rows)",
            samples[samples.len() / 2],
            samples[(samples.len() as f64 * 0.95) as usize],
            app.listing.len()
        );
    }
}

// A header-click sort: `sort_rows` over shuffled rows, the work a sort click used to do on
// the UI thread in the frame that took the key. The name column pays a locale collation
// (`natural_cmp`) per comparison; the size column is a scalar compare, so the pair says how
// much of the stall is collation. 2,000 rows is the size the worker sort gates on. Named
// `perf_sort_rows` because `perf_sort` below (from the parked-only sort) times `Listing::sort`.
#[test]
#[ignore]
fn perf_sort_rows() {
    use crate::app::Entry;
    use crate::app::listing::sort_rows;
    use rune_kit::SortDir;

    fn shuffled(count: usize) -> Vec<String> {
        let mut names: Vec<String> = (0..count).map(|i| format!("file{i}.txt")).collect();
        // Deterministic xorshift shuffle, so runs are comparable without a rand dependency.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in (1..names.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = (state % (i as u64 + 1)) as usize;
            names.swap(i, j);
        }
        names
    }

    fn rows(names: &[String]) -> Vec<Entry> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut entry = Entry::fixture(name, false);
                entry.size = (i as u64).wrapping_mul(2_654_435_761) % 1_000_003;
                entry
            })
            .collect()
    }

    for count in [2_000usize, 20_000] {
        let names = shuffled(count);
        for column in ["name", "size"] {
            let direction = SortDir::Ascending;
            // One warm-up sort, then timed sorts over fresh shuffled rows each rep.
            let mut warm = rows(&names);
            sort_rows(&mut warm, column, direction, false);
            black_box(&warm[0].name);
            let reps = if count > 2_000 { 7 } else { 15 };
            let mut samples = Vec::with_capacity(reps);
            for _ in 0..reps {
                let mut entries = rows(&names);
                let at = Instant::now();
                sort_rows(&mut entries, column, direction, false);
                samples.push(at.elapsed().as_secs_f64() * 1e3);
                black_box(&entries[0].name);
                black_box(&entries[entries.len() - 1].name);
            }
            samples.sort_by(f64::total_cmp);
            println!(
                "sort_rows {column} {count}: median {:.2} ms (reps={reps})",
                samples[samples.len() / 2]
            );
        }
    }
}

// A closed pane's content used to be built every frame and thrown away in its 0-width slot:
// the inspector copied up to 6,000 preview characters and formatted times for a pane nobody
// could see, and the sidebar rebuilt every section. This times whole frames with both panes
// shut against both open, on a 10k listing with a full 6,000-character preview loaded. Each
// frame invalidates first, so it rebuilds the view instead of coasting on the last one.
// Report only: no timing assertion, CI noise is not a gate.
#[test]
#[ignore]
fn perf_closed_panes() {
    let (dir, mut rt) = list_runtime(10_000);
    std::fs::write(dir.path().join("file00.txt"), "a".repeat(6_000)).unwrap();
    rt.state.select_id("f:file00.txt");
    rt.state.settle_read();
    assert!(
        matches!(&rt.state.preview, Some(crate::app::Preview::Text(body)) if body.chars().count() == 6_000),
        "the bench needs the full 6,000-character preview loaded"
    );
    // Let the pane springs settle, so no sample pays for the open/close motion.
    let settle = |rt: &mut Runtime<App>| {
        for _ in 0..10 {
            rt.frame(0.25);
        }
    };
    rt.state.sidebar.set_open(false);
    rt.state.inspector.set_open(false);
    settle(&mut rt);
    let mut reports = vec![measure(
        "panes closed 10000",
        &mut rt,
        200,
        Runtime::invalidate,
    )];
    rt.state.sidebar.set_open(true);
    rt.state.inspector.set_open(true);
    settle(&mut rt);
    reports.push(measure(
        "panes open 10000",
        &mut rt,
        200,
        Runtime::invalidate,
    ));
    print(&reports);
    for r in &reports {
        println!("{}: {:.2} ms median", r.label, r.median);
    }
}

// External-drag feedback on every pointer move: `ext_drop_feedback` runs per target under the
// pointer and, for a Move, re-checks every carried source against the destination (same-folder,
// into-itself, readability/volume in `move_preflight`). Each sample is one Shift drag (a Move)
// over an alternating destination folder row plus the frame that evaluates it; the sources live
// outside the folder on screen so the app's own rows stay out of the timing. Fixtures are built
// before the clock starts; reports only, no threshold asserted.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_ext_drop_feedback_move() {
    for kind in ["files", "folders"] {
        for count in [1usize, 10, 100, 1000] {
            let holder = tempfile::tempdir().unwrap();
            std::fs::create_dir(holder.path().join("alpha")).unwrap();
            std::fs::create_dir(holder.path().join("beta")).unwrap();
            let outside = tempfile::tempdir().unwrap();
            let mut paths = Vec::with_capacity(count);
            for i in 0..count {
                let path = outside.path().join(format!("item{i:04}"));
                if kind == "files" {
                    std::fs::write(&path, "x").unwrap();
                } else {
                    std::fs::create_dir(&path).unwrap();
                }
                paths.push(path);
            }
            let mut rt = runtime(app(&holder));
            rt.frame(0.0);
            let dests = [
                rt.find("f:alpha").expect("the alpha row is on screen"),
                rt.find("f:beta").expect("the beta row is on screen"),
            ];
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            let ops = rune::DragOperations::COPY | rune::DragOperations::MOVE;
            for i in 0..5 {
                rt.drag_files_with(paths.clone(), Some(dests[i % 2]), shift, ops);
                rt.frame(1.0 / 60.0);
            }
            let mut samples = Vec::with_capacity(50);
            for i in 0..50 {
                let carried = paths.clone();
                let at = Instant::now();
                rt.drag_files_with(carried, Some(dests[i % 2]), shift, ops);
                rt.frame(1.0 / 60.0);
                samples.push(at.elapsed().as_secs_f64() * 1e3);
            }
            black_box(&paths);
            samples.sort_by(f64::total_cmp);
            println!(
                "ext_drop_feedback move {kind} {count}: median {:.3} ms, p95 {:.3} ms",
                samples[samples.len() / 2],
                samples[(samples.len() as f64 * 0.95) as usize]
            );
        }
    }
}

// Directory listing scan: re-reading a folder stats every entry, and a symlink
// historically cost a second stat for its target. This times the real scan
// entry point (`reload` + `settle_scan`, the worker `Scan::read` behind them)
// over a folder built once outside the timed region: 10,000 plain files plus
// 10,000 symlinks to them (symlinks only where the platform makes them).
//
// Run with:
//
// ```sh
// cargo test --release perf_listing_scan -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_listing_scan() {
    let dir = TempDir::new().unwrap();
    for i in 0..10_000 {
        std::fs::write(dir.path().join(format!("file{i:05}.txt")), "x").unwrap();
    }
    #[cfg(unix)]
    for i in 0..10_000 {
        std::os::unix::fs::symlink(
            dir.path().join(format!("file{i:05}.txt")),
            dir.path().join(format!("link{i:05}.txt")),
        )
        .unwrap();
    }
    let mut app = app(&dir);
    let rows = app.listing.folder_len();
    let expected_rows = if cfg!(unix) { 20_000 } else { 10_000 };
    let contents = if cfg!(unix) {
        "10000 files + 10000 symlinks"
    } else {
        "10000 files"
    };
    for _ in 0..20 {
        app.reload();
        app.settle_scan();
    }
    let mut samples = Vec::with_capacity(50);
    for _ in 0..50 {
        let at = Instant::now();
        app.reload();
        app.settle_scan();
        assert_eq!(app.listing.folder_len(), expected_rows);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let p95 = samples[(samples.len() as f64 * 0.95) as usize];
    eprintln!(
        "perf_listing_scan {rows} rows ({contents}): \
         median {:.3} ms, p95 {:.3} ms per scan",
        median, p95
    );
}

// The command bar on every keystroke: opening it lists every action in the palette at the
// empty query, and each typed or erased letter re-filters that list and rebuilds the rows the
// panel shows. `rt.key` queues the event, so the frame after it is the one that pays, the
// same path `perf_typeahead` times. The script types two words letter by letter and erases
// each, so the samples cover the full action count at the empty query as well as the short
// filtered lists; each step reports its own median so a reader can see the cost by query.
#[test]
#[ignore]
fn perf_palette_keystroke() {
    let (_dir, mut rt) = list_runtime(200);
    rt.state.open_palette();
    rt.invalidate();
    rt.frame(0.1);
    let full = rt.state.palette_actions().len();
    println!("perf_palette_keystroke: {full} actions at the empty query");
    let mut steps: Vec<(String, Key)> = Vec::new();
    for word in ["rename", "toggle"] {
        let mut query = String::new();
        for ch in word.chars() {
            query.push(ch);
            steps.push((format!("type `{query}`"), Key::Text(ch.to_string())));
        }
        while !query.is_empty() {
            query.pop();
            steps.push((format!("erase to `{query}`"), Key::Backspace));
        }
    }
    let send = |rt: &mut Runtime<App>, key: &Key| {
        rt.key(KeyEvent {
            key: key.clone(),
            mods: Mods::default(),
        });
    };
    for _ in 0..5 {
        for (_, key) in &steps {
            send(&mut rt, key);
            rt.frame(1.0 / 60.0);
        }
    }
    let reps = 25;
    let mut samples: Vec<Vec<f64>> = vec![Vec::with_capacity(reps); steps.len()];
    let mut all: Vec<f64> = Vec::with_capacity(reps * steps.len());
    for _ in 0..reps {
        for (index, (_, key)) in steps.iter().enumerate() {
            send(&mut rt, key);
            let at = Instant::now();
            rt.frame(1.0 / 60.0);
            let ms = at.elapsed().as_secs_f64() * 1e3;
            samples[index].push(ms);
            all.push(ms);
        }
    }
    let median = |values: &mut [f64]| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    for ((label, _), values) in steps.iter().zip(samples.iter_mut()) {
        println!(
            "perf_palette_keystroke {label:<16} {:.3} ms median over {} keystrokes",
            median(values),
            values.len()
        );
    }
    println!(
        "perf_palette_keystroke overall: {:.3} ms median over {} keystrokes ({} actions at the empty query)",
        median(&mut all),
        all.len(),
        full
    );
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

// A width change that keeps the grid's column count still reflows nothing, yet the resize
// path queues a reveal of the focused tile, whose scan walks the whole listing on the next
// poll. This alternates the viewport between two widths inside one column band (no reflow,
// reveal still queued) and between widths either side of the band's edge (reflow, reveal
// genuinely owed), with the last of 20,000 rows focused so the owed scan is at its longest.
// The crossing scenario is the control: it pays the reveal on either side of the gate.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_grid_reflow() {
    let (_dir, mut rt) = grid_runtime(20_000);
    rt.frame(0.1);
    let last = rt
        .state
        .listing
        .row_id(rt.state.listing.len() - 1)
        .expect("the folder has rows")
        .to_owned();
    rt.state.select_id(&last);
    rt.frame(0.1);
    assert_eq!(rt.state.listing.focused(), Some(last.as_str()));
    assert!(rt.state.is_grid(), "the runtime starts in the grid");
    let columns = rt.state.grid_columns();
    assert!(columns > 1, "the window fits several tiles across");
    let rows_width = rt.state.rows_view[2];
    assert!(rows_width > 0.0, "the rows viewport has been sized");
    let (viewport_width, viewport_height) = rt.viewport();
    // `grid_columns`' band for `columns` columns starts at this rows width.
    let cell = TILE_WIDTH + TILE_GAP;
    let band_low = 2.0 * GRID_PAD - TILE_GAP + columns as f32 * cell;
    let for_rows = |rows: f32| viewport_width + (rows - rows_width);
    let within = [for_rows(band_low + 8.0), for_rows(band_low + 24.0)];
    let crossing = [for_rows(band_low - 8.0), for_rows(band_low + 8.0)];
    for (width, want) in [
        (within[0], columns),
        (within[1], columns),
        (crossing[0], columns - 1),
        (crossing[1], columns),
    ] {
        rt.set_viewport((width, viewport_height), 2.0);
        // Settle a few frames so the resized layout lands in `rows_view` (and thus
        // `grid_columns`) before asserting; one frame may still be relayouting.
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            rt.state.grid_columns(),
            want,
            "viewport width {width} lands on {want} columns"
        );
    }
    rt.set_viewport((viewport_width, viewport_height), 2.0);
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    let mut reports = Vec::new();
    for (label, widths) in [
        ("grid 20000 reflow within-column", within),
        ("grid 20000 reflow crossing", crossing),
    ] {
        let tick = std::cell::Cell::new(0usize);
        reports.push(measure(label, &mut rt, 60, |rt| {
            let width = widths[tick.get() % widths.len()];
            tick.set(tick.get() + 1);
            rt.set_viewport((width, viewport_height), 2.0);
        }));
    }
    print(&reports);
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

// The first find beside a settled index, on a ~19,600-path tree whose heavy folder is
// gitignored (`ignored-heavy/`, which fff's walker skips and the supplement walks). On the
// unfixed code that first `apply_filter` enumerates the supplement synchronously inside the
// keystroke frame; fixed, the enumeration runs on a worker beside the index build, so the
// first find after the index settles is warm-cost ranked-only until the supplement lands.
// Each cold rep rebuilds the app and settles the search outside the timed region, then times
// the first `apply_filter` beside the ready index; `landed` separately times from the build
// starting until a supplement-only row (a hidden notes file) is on screen, which before the
// fix includes the in-frame enumeration and after it is just the overlapped worker walks.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_supplement_first() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "ignored-heavy/\n").unwrap();
    for sub in 0..80 {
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
    let ignored = dir.path().join("ignored-heavy");
    std::fs::create_dir(&ignored).unwrap();
    for i in 0..1_950 {
        std::fs::write(ignored.join(format!("zz-ignored-{i:04}.txt")), "x").unwrap();
        std::fs::write(ignored.join(format!("notes-ignored-{i:04}.txt")), "x").unwrap();
    }
    let deep = dir.path().join("sub000").join("nested").join("inner");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("notes-deep.txt"), "x").unwrap();
    let has = |app: &App, name: &str| {
        (0..app.listing.len())
            .filter_map(|i| app.listing.row(i))
            .any(|entry| entry.name == name)
    };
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
    let mut expected: Option<Vec<(Option<String>, String, std::path::PathBuf)>> = None;
    let mut cold = Vec::with_capacity(5);
    let mut landed = Vec::with_capacity(5);
    let mut settled = None;
    for _ in 0..5 {
        let mut app = app(&dir);
        app.show_hidden = true;
        app.search = TextEdit::new("notes");
        let started = Instant::now();
        app.apply_filter();
        app.settle_find();
        let at = Instant::now();
        app.apply_filter();
        cold.push(at.elapsed().as_secs_f64() * 1e3);
        landed.push(started.elapsed().as_secs_f64() * 1e3);
        assert!(
            has(&app, ".notes-hidden-000-00.txt"),
            "a hidden supplement row is found"
        );
        assert!(
            has(&app, "notes-ignored-0000.txt"),
            "an ignored-dir supplement row is found"
        );
        assert!(
            has(&app, "notes-deep.txt"),
            "the deep supplement row is found"
        );
        let got = triples(&app);
        match &expected {
            None => expected = Some(got),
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
    assert_eq!(
        Some(&triples(&settled)),
        expected.as_ref(),
        "the warm cached find sees the same rows as the cold first find"
    );
    cold.sort_by(f64::total_cmp);
    warm.sort_by(f64::total_cmp);
    landed.sort_by(f64::total_cmp);
    eprintln!(
        "perf_supplement_first cold first find (~19600 paths): {:.3} ms median",
        cold[cold.len() / 2]
    );
    eprintln!(
        "perf_supplement_first warm cached find: {:.3} ms median ({} rows)",
        warm[warm.len() / 2],
        settled.listing.len()
    );
    eprintln!(
        "perf_supplement_first time-to-supplement-landed: {:.3} ms median",
        landed[landed.len() / 2]
    );
}

// A header sort while a recursive search shows: the shown rows are search
// results the next filter run replaces, so only the parked folder rows need
// the sort. Times `Listing::sort` over 20,000 parked rows plus 20,000 shown
// search rows, with the shuffled fixture built outside the timed region.
#[test]
#[ignore]
fn perf_sort() {
    const COUNT: usize = 20_000;
    // A stride coprime with COUNT permutes the names and sizes deterministically.
    let shuffled = |offset: usize| -> Vec<Entry> {
        (0..COUNT)
            .map(|i| {
                let mut entry = Entry::fixture(
                    &format!("file{:05}.txt", (i * 7919 + offset) % COUNT),
                    false,
                );
                entry.size = ((i * 104_729 + offset) % COUNT) as u64;
                entry
            })
            .collect()
    };
    let searching = || {
        let mut listing = Listing::default();
        listing.adopt(shuffled(0));
        listing.apply(
            "file",
            Some(Found {
                entries: shuffled(977),
                truncated: false,
            }),
            &Rules::default(),
            true,
        );
        black_box(listing.is_searching());
        listing
    };
    for column in ["name", "size"] {
        let sort = (column.to_owned(), SortDir::Ascending);
        let mut warm = searching();
        warm.sort(&sort, true);
        black_box(&warm);
        let mut samples = Vec::with_capacity(21);
        for _ in 0..21 {
            let mut listing = searching();
            let at = Instant::now();
            listing.sort(&sort, true);
            samples.push(at.elapsed().as_secs_f64() * 1e3);
            black_box(&listing);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "perf_sort {column} {COUNT}: {:.3} ms",
            samples[samples.len() / 2]
        );
    }
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

// A pointer press on a row name, left held: the file drag exists but is not travelling, which
// is all `drop_row` and `resolve_transfer` read. The caller rewrites the drag's public row
// fields to stage the aim it times.
fn pressed_drag(rt: &mut Runtime<App>) {
    let (x, y) = name_point(rt, "f:file00.txt");
    rt.pointer_down(x, y);
    rt.frame(0.05);
}

// Mid-drag, a reload reorders the rows under the cached index: `drop_row` rescans the whole
// listing for the aimed path, and every visible row's version and body ask it again. The aim
// is staged on the last of 20k rows with the cached index at 0, so each call scans all 20k.
#[test]
#[ignore]
fn perf_drop_row_stale() {
    let (_dir, mut rt) = list_runtime(20_000);
    pressed_drag(&mut rt);
    let last = rt.state.listing.len() - 1;
    let path = rt
        .state
        .listing
        .row(last)
        .expect("the last row")
        .path
        .clone();
    let drag = rt
        .state
        .file_drag
        .as_mut()
        .expect("the press starts a drag");
    drag.row = Some(0);
    drag.row_path = Some(path);
    for _ in 0..10 {
        black_box(rt.state.drop_row());
    }
    let mut samples = Vec::new();
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..1_000 {
            black_box(rt.state.drop_row());
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "drop_row stale index, 20000 rows: {:.3} ms per 1000 calls (median of 15)",
        median(&mut samples)
    );
}

// `resolve_transfer` runs on every pointer move while dragging: it only needs the first
// selected row's path, to ask whether the drop stays on this volume. With all 20k rows
// selected, collecting every selected id just to take the first shows up in full.
#[test]
#[ignore]
fn perf_resolve_transfer_first() {
    let (dir, mut rt) = list_runtime(20_000);
    pressed_drag(&mut rt);
    rt.state.listing.select_all();
    let destination = dir.path().to_path_buf();
    let drag = rt
        .state
        .file_drag
        .as_ref()
        .expect("the press starts a drag");
    for _ in 0..10 {
        black_box(rt.state.resolve_transfer(drag, &destination, false));
    }
    let mut samples = Vec::new();
    for _ in 0..15 {
        let at = Instant::now();
        for _ in 0..1_000 {
            black_box(rt.state.resolve_transfer(drag, &destination, false));
        }
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "resolve_transfer first selected, 20000 rows: {:.3} ms per 1000 calls (median of 15)",
        median(&mut samples)
    );
}

// What `file1999` completes to: the name itself first (`.` sorts before the `0` of
// `file19990.txt`), then the next seven of the ten names it prefixes, in panel order.
fn file1999_suggestions() -> Vec<String> {
    let mut expected = vec!["file1999.txt".to_owned()];
    expected.extend((19_990..19_997).map(|i| format!("file{i}.txt")));
    expected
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

// The exact panel `prefix` offers in `perf_pick_completion`'s folder, in panel order. Only
// the two prefixes that bench types are pinned here.
fn assert_suggestions(app: &App, prefix: &str) {
    let expected = if prefix == "f" {
        (0..8)
            .map(|i| format!("file{i:02}.txt"))
            .collect::<Vec<_>>()
    } else {
        file1999_suggestions()
    };
    assert_eq!(
        suggestion_texts(app),
        expected,
        "the names `{prefix}` completes to, in panel order"
    );
}

// One simulated keystroke in the picker's field: the text lands, completion begins, and the
// next poll's sync is timed. Beginning clears what the list was built for on the unfixed code,
// so the sync always rebuilds it; a fix that keeps that gate honest times accordingly.
fn pick_keystroke(app: &mut App, prefix: &str, samples: &mut Vec<f64>) {
    app.pick_name().text = prefix.to_owned();
    app.begin_pick_suggestions();
    let at = Instant::now();
    black_box(app.sync_pick_suggestions());
    samples.push(at.elapsed().as_secs_f64() * 1e3);
}

// Typing in the picker's field completes against the folder the typed prefix points into. The
// first shape repeats one prefix, as a key that leaves the text standing does; the second
// alternates two, as real typing changes the text every keystroke. Both run against one
// 20,000-file folder built outside the timing, and the assertions pin the exact suggestions
// each prefix offers so a faster path has to offer the same ones.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_pick_completion() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    app.pick = Some(Pick::new(&Request {
        mode: Mode::Open,
        multiple: false,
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
    }));
    let mut warm = Vec::new();
    pick_keystroke(&mut app, "f", &mut warm);
    assert_eq!(
        suggestion_texts(&app),
        (0..8)
            .map(|i| format!("file{i:02}.txt"))
            .collect::<Vec<_>>(),
        "the first eight names `f` completes to, in panel order"
    );
    pick_keystroke(&mut app, "file1999", &mut warm);
    assert_eq!(
        suggestion_texts(&app),
        file1999_suggestions(),
        "the first eight names `file1999` completes to, in panel order"
    );
    let scenarios: [(&str, &[&str]); 3] = [
        ("f, text unchanged", &["f"]),
        ("file1999, text unchanged", &["file1999"]),
        ("f/file1999 alternating", &["f", "file1999"]),
    ];
    for (label, prefixes) in scenarios {
        let mut samples = Vec::with_capacity(20);
        let mut last = "";
        for i in 0..20 {
            let prefix = prefixes[i % prefixes.len()];
            pick_keystroke(&mut app, prefix, &mut samples);
            // Outside the timed sync in `pick_keystroke`: pin every step, the alternating
            // `f` steps included, not only the warm-up and the final state.
            assert_suggestions(&app, prefix);
            last = prefix;
        }
        // Again after the loop, outside its timing, for the prefix it ended on.
        assert_suggestions(&app, last);
        samples.sort_by(f64::total_cmp);
        println!(
            "pick completion {label:<28} {:.3} ms/keystroke",
            samples[samples.len() / 2]
        );
    }
    assert_eq!(
        suggestion_texts(&app),
        file1999_suggestions(),
        "the last alternating keystroke still completes `file1999` the same way"
    );
}

// The picker's per-row filter check over a folder nothing matches: a `*.txt` folder under the
// portal's fourteen-glob `image/*` filter, so every row pays every glob. `pick_matches` is the
// call each realized row makes for its memo version (and again in its body on a rebuild), so
// this isolates what view builds pay before memoization can help. Run with:
// `cargo test --release perf_pick_glob -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore]
fn perf_pick_glob_matches() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    let request = crate::app::pick::parse(&[
        "--pick".to_owned(),
        "--filter".to_owned(),
        "Images:*.png,*.jpg,*.jpeg,*.gif,*.webp,*.svg,*.bmp,*.tif,*.tiff,*.avif,*.heic,*.ico,*.xcf,*.psd"
            .to_owned(),
    ])
    .unwrap()
    .expect("a picker request");
    assert_eq!(request.filters[0].globs.len(), 14);
    app.pick = Some(crate::app::pick::Pick::new(&request));
    assert_eq!(
        app.listing.len(),
        20_000,
        "the whole folder is realized as rows"
    );
    let mut matched = 0usize;
    let mut seen = 0usize;
    // One warm pass so first-touch costs are not in the sample.
    for i in 0..app.listing.len() {
        if let Some(entry) = app.listing.row(i) {
            seen += 1;
            matched += usize::from(app.pick_matches(entry));
        }
    }
    assert_eq!(seen, 20_000, "the warm pass saw every row");
    let at = Instant::now();
    for _ in 0..100 {
        seen = 0;
        for i in 0..app.listing.len() {
            if let Some(entry) = app.listing.row(i) {
                seen += 1;
                matched += usize::from(black_box(app.pick_matches(entry)));
            }
        }
        assert_eq!(seen, 20_000, "every timed pass saw every row");
    }
    let elapsed = at.elapsed().as_secs_f64() * 1e3;
    println!(
        "pick_matches 20000 *.txt rows x14 image globs x100: {:.2} ms total, {:.3} ms per pass, matched {matched}",
        elapsed,
        elapsed / 100.0
    );
    assert_eq!(matched, 0, "no .txt row matches an image filter");
}

// Every row's version computation probes for a thumbnail, and only images and APKs are ever
// queued one, so on an all-text folder every probe is a path allocation and a hash that can
// only miss. This times 100k has_thumbnail calls on such entries through the App entry point
// the row versions use, with thumbnails on (the default).
//
// Run with:
//
// ```sh
// cargo test --release perf_thumb_probe_text_entries -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_thumb_probe_text_entries() {
    let dir = long_folder(200);
    let app = app(&dir);
    assert!(app.config.show_thumbnails, "thumbnails start on");
    let entries: Vec<&crate::app::Entry> = (0..app.listing.len())
        .filter_map(|i| app.listing.row(i))
        .collect();
    assert!(!entries.is_empty(), "the folder has rows to probe");
    assert!(
        entries.iter().all(|entry| !entry.is_image && !entry.is_apk),
        "every row is text: none is ever queued a thumbnail"
    );
    let probe = |app: &App| {
        let mut hits = 0usize;
        for k in 0..100_000 {
            hits += app.has_thumbnail(entries[k % entries.len()]) as usize;
        }
        hits
    };
    assert_eq!(probe(&app), 0, "no text row has a thumbnail");
    for _ in 0..2 {
        black_box(probe(&app));
    }
    let mut samples = Vec::new();
    for _ in 0..5 {
        let at = Instant::now();
        black_box(probe(&app));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "thumb probe has_thumbnail on text entries, 100k calls: median {:.3} ms, p95 {:.3} ms",
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize]
    );
}

// A watcher event storm: a build or a formatter writing file after file into the watched
// folder, one frame between writes so each landing is its own frame. Without a debounce
// every frame that hears of a change relists the whole folder (and drops the search index);
// the timed region therefore covers the storm plus the wait for the last file to land.
//
// Run with:
//
// ```sh
// cargo test --release perf_watcher_storm -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_watcher_storm() {
    let dir = long_folder(20_000);
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    let mut rt = runtime(app);
    rt.frame(0.0);
    // Untimed warm-up: the watcher opens and lands its one reconciliation read.
    for _ in 0..200 {
        if rt.state.watchers() == 1 {
            break;
        }
        rt.frame(0.1);
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..5 {
        rt.frame(0.1);
    }
    rt.state.settle_scan();

    let at = Instant::now();
    let mut redraws = 0usize;
    for i in 0..200 {
        std::fs::write(dir.path().join(format!("storm-{i:03}.txt")), "x").unwrap();
        std::thread::sleep(Duration::from_millis(3));
        if rt.frame(1.0 / 60.0) {
            redraws += 1;
        }
    }
    let mut settled = false;
    for _ in 0..600 {
        if rt.frame(0.1) {
            redraws += 1;
        }
        settled = (0..rt.state.listing.len())
            .filter_map(|i| rt.state.listing.row(i))
            .any(|entry| entry.name == "storm-199.txt");
        if settled {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let ms = at.elapsed().as_secs_f64() * 1e3;
    std::hint::black_box(redraws);
    eprintln!(
        "perf_watcher_storm: {ms:.2} ms total, {redraws} redraw frames, settled={settled}, \
         files=20000 writes=200"
    );
    assert!(
        settled,
        "watcher storm never settled: last written file never landed in the listing"
    );
}

// The batch-planning cost of a multi-item paste: `without_descendants` decides which
// clipboard paths sit under another path in the batch, and the paste caller asks it
// from the one `symlink_metadata` per source it already took. The fixture is built
// once, outside the timed region: `count` flat files (no ancestor in the batch
// short-circuits anything) plus ten folders with a file inside each, held together
// with their folder.
//
// Run with:
//
// ```sh
// cargo test --release perf_paste_plan_without_descendants -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_paste_plan_without_descendants() {
    fn median_p95(mut samples: Vec<f64>) -> (f64, f64) {
        samples.sort_by(f64::total_cmp);
        (
            samples[samples.len() / 2],
            samples[(samples.len() as f64 * 0.95) as usize],
        )
    }
    for count in [200usize, 1_000, 10_000] {
        let dir = tempfile::tempdir().unwrap();
        let mut items: Vec<PathBuf> = (0..count)
            .map(|i| {
                let path = dir.path().join(format!("file{i:05}.txt"));
                std::fs::write(&path, "x").unwrap();
                path
            })
            .collect();
        for group in 0..10 {
            let folder = dir.path().join(format!("group{group}"));
            std::fs::create_dir(&folder).unwrap();
            let inner = folder.join("inner.txt");
            std::fs::write(&inner, "x").unwrap();
            items.push(folder);
            items.push(inner);
        }
        let kept = count + 10;
        let run = || {
            black_box(crate::app::without_descendants(
                &items,
                |path| path.as_path(),
                |path| {
                    crate::vfs::symlink_metadata(path)
                        .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
                },
            ))
        };
        assert_eq!(
            run().len(),
            kept,
            "a folder and its inner file land once, under the folder"
        );
        // Fewer repetitions at 10k, where the pairwise rule this replaced took
        // seconds per run; three samples still pin a median.
        let (warmups, sample_count) = if count >= 10_000 { (1, 3) } else { (2, 5) };
        for _ in 0..warmups {
            black_box(run());
        }
        let mut samples = Vec::new();
        for _ in 0..sample_count {
            let at = Instant::now();
            black_box(run());
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        let (median, p95) = median_p95(samples);
        eprintln!(
            "without_descendants paste-plan {count} files + 10 folders: \
             median {median:.3} ms, p95 {p95:.3} ms (kept {kept})"
        );
    }
}

// The cut-paste planning cost over a 10k-file same-volume batch: this mirrors the
// pre-move half of the `cut` branch in `paste_paths` (src/app/files.rs) — descendant
// drop, per-source existence, same-folder and into-itself checks, the destination
// name probe and the folded-name claim — over flat files in one source folder headed
// to an empty sibling destination, built once outside the timed region. The moves
// themselves are not timed. The checks priced are the production helpers that branch
// calls, re-exported for tests, so the samples carry the stats and canonicalizes a
// select-all cut actually pays before anything moves.
//
// Run with:
//
// ```sh
// cargo test --release perf_paste_plan_cut -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_paste_plan_cut() {
    let count = 10_000usize;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let destination = dir.path().join("destination");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&destination).unwrap();
    let items: Vec<PathBuf> = (0..count)
        .map(|i| {
            let path = source.join(format!("file{i:05}.txt"));
            std::fs::write(&path, "x").unwrap();
            path
        })
        .collect();
    let plan_once = || {
        let canon_destination = crate::vfs::canonicalize(&destination).ok();
        let metas: Vec<Option<crate::vfs::Metadata>> = items
            .iter()
            .map(|path| crate::vfs::symlink_metadata(path).ok())
            .collect();
        let indexed: Vec<(PathBuf, usize)> = items
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, path)| (path, index))
            .collect();
        let kept = crate::app::without_descendants(
            &indexed,
            |(path, _)| path.as_path(),
            |(_, index)| {
                metas[*index]
                    .as_ref()
                    .is_some_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
            },
        );
        let mut claimed: HashSet<String> = HashSet::new();
        let mut blocked = 0usize;
        let mut plan: Vec<(PathBuf, String)> = Vec::with_capacity(kept.len());
        for (path, index) in &kept {
            let Some(meta) = metas[*index].as_ref() else {
                blocked += 1;
                continue;
            };
            if path.parent().is_some_and(|parent| {
                crate::app::same_folder_canon(parent, &destination, canon_destination.as_deref())
            }) {
                blocked += 1;
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                blocked += 1;
                continue;
            };
            if crate::app::into_itself_canon(path, &destination, canon_destination.as_deref(), meta)
            {
                blocked += 1;
                continue;
            }
            if crate::vfs::lexists(&destination.join(&name))
                || claimed.contains(&crate::app::folded_name(&name))
            {
                blocked += 1;
            }
            claimed.insert(crate::app::folded_name(&name));
            plan.push((path.clone(), name));
        }
        (plan, blocked)
    };
    assert_eq!(
        plan_once().0.len(),
        count,
        "every flat file plans to the empty destination"
    );
    black_box(plan_once());
    let mut samples = Vec::new();
    for _ in 0..3 {
        let at = Instant::now();
        black_box(plan_once());
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let p95 = samples[(samples.len() as f64 * 0.95) as usize];
    eprintln!(
        "paste-plan cut {count} files same-volume: median {median:.3} ms, p95 {p95:.3} ms \
         (planned {count})"
    );
}

// Native proxy for the redundant scan an OPFS save completion used to trigger on the web
// build: `opfs_done` marked the browser state dirty, the next poll saw `take_dirty()` and
// called `reload()`, which runs a full `Scan::read` and applies it — even though navigation
// (`show`) already reloads, and a settings/keybind save changes no folder listing. There is
// no OPFS in a native test, so this times one such scan directly: `reload()` + `settle_scan()`
// is exactly that `Scan::read` plus its apply. Code-traced counts: before the fix, 1 redundant
// scan per OPFS save/removal completion (2 scans per navigation that saved session first);
// after, 0. The median below is the per-scan cost that count multiplies.
#[test]
#[ignore]
fn perf_opfs_second_scan() {
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        for _ in 0..5 {
            rt.state.reload();
            rt.state.settle_scan();
        }
        let rows = rt.state.listing.folder_len();
        let iterations = 20usize;
        let mut samples = Vec::with_capacity(iterations);
        for _ in 0..iterations {
            let at = Instant::now();
            rt.state.reload();
            rt.state.settle_scan();
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        println!(
            "perf_opfs_second_scan count={count} rows={rows} scans=1_per_iter iterations={iterations} entries_scanned={} median_ms={median:.3} mean_ms={mean:.3} redundant_scans_per_opfs_save_before=1 after=0",
            rows * iterations
        );
    }
}

// The sidebar rebuilds its rows every frame, and building a row asks whether its place is
// still there and which folder it opens. This times whole forced-commit frames (the
// `perf_forced_commit` shape) over a synthetic sidebar of folder places built once outside
// the timed region, at 50 and 200 places: the gap between the two medians is the per-place
// cost the sidebar build pays, stat calls included.
//
// Run with:
//
// ```sh
// cargo test --release perf_sidebar_places -- --ignored --nocapture --test-threads=1
// ```
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_sidebar_places() {
    let mut reports = Vec::new();
    for count in [50usize, 200] {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = Vec::new();
        for i in 0..count {
            let folder = dir.path().join(format!("place{i:03}"));
            std::fs::create_dir(&folder).unwrap();
            rows.push((
                format!("folder:{}", folder.display()),
                folder.display().to_string(),
            ));
        }
        let state = tempfile::tempdir().unwrap();
        let file = state.path().join(crate::places::FILE);
        write_places(&file, &rows, "");
        let mut app = app(&dir);
        app.places = Places::at(file);
        let mut rt = runtime(app);
        rt.frame(0.0);
        reports.push(measure(
            &format!("sidebar {count} places"),
            &mut rt,
            120,
            Runtime::invalidate,
        ));
    }
    print(&reports);
    let slope = (reports[1].median - reports[0].median) / 150.0;
    eprintln!("sidebar_places per-place slope: {slope:.4} ms/place");
}

// Search-mode watcher flips: entering a search upgrades the folder watcher to recursive
// and clearing it downgrades, each respawning the worker and re-registering the whole
// subtree (notify walks it adding a watch per folder), so on the first keystroke that
// walk competes with the search index build. Times flip-to-search and flip-to-plain
// (`apply_filter` plus the settle that lands the watcher) alternating over a tree of
// 1,000 subfolders, after a pre-warm that builds the finder index and opens the
// recursive watcher; raw navigate settles are the path-change baseline a mode flip
// should not have to pay. Every settle asserts one watcher is open, so no sample
// times a flip that has not landed.
//
// Run with:
// cargo test --release perf_watch_retarget -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_watch_retarget() {
    let dir = TempDir::new().unwrap();
    for sub in 0..1_000 {
        let folder = dir.path().join(format!("sub{sub:04}"));
        std::fs::create_dir(&folder).unwrap();
        for i in 0..3 {
            std::fs::write(folder.join(format!("notes-{i}.txt")), "x").unwrap();
        }
    }
    let mut app = app(&dir);
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    app.watch(wake);
    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the folder starts watched");
    // Pre-warm, untimed: the finder index is built and the watcher upgraded recursive.
    app.search = TextEdit::new("notes");
    app.apply_filter();
    app.settle_find();
    app.settle_scan();
    assert_eq!(app.watchers(), 1, "the search watcher is open");
    assert!(
        app.listing.len() > 100,
        "the pre-warm search found the deep notes files"
    );
    let settle = |app: &mut App| {
        app.settle_find();
        app.settle_scan();
        assert_eq!(app.watchers(), 1, "each flip's watcher has landed");
    };
    let mut to_search = Vec::with_capacity(20);
    let mut to_plain = Vec::with_capacity(20);
    for _ in 0..20 {
        app.search.clear();
        let at = Instant::now();
        app.apply_filter();
        settle(&mut app);
        to_plain.push(at.elapsed().as_secs_f64() * 1e3);
        app.search = TextEdit::new("notes");
        let at = Instant::now();
        app.apply_filter();
        settle(&mut app);
        to_search.push(at.elapsed().as_secs_f64() * 1e3);
    }
    app.search.clear();
    app.apply_filter();
    settle(&mut app);
    let sub = dir.path().join("sub0500");
    let root = dir.path().to_path_buf();
    let mut navigate = Vec::with_capacity(20);
    for i in 0..20 {
        let target = if i % 2 == 0 {
            sub.clone()
        } else {
            root.clone()
        };
        let at = Instant::now();
        app.navigate(target);
        settle(&mut app);
        navigate.push(at.elapsed().as_secs_f64() * 1e3);
    }
    for (label, samples) in [
        ("flip_to_search", &mut to_search),
        ("flip_to_plain", &mut to_plain),
        ("navigate", &mut navigate),
    ] {
        eprintln!(
            "perf_watch_retarget {label}: median {:.3} ms ({} samples)",
            median(samples),
            samples.len()
        );
    }
}

// A column drag lands at display rate with sub-pixel deltas: `Phase::Move` stores the raw
// float width, so a 100/101pt wobble changed the memo key of every materialized row. The
// resize runs inside a drag handler in the app, which marks state changed; `invalidate`
// plays that part here, since a direct state write alone does not re-run the view. The
// constant-width run is the floor a rebuilding frame pays when the stored width does not
// change.
#[test]
#[ignore]
fn perf_column_drag() {
    let mut reports = Vec::new();
    for count in [200usize, 20_000] {
        let (_dir, mut rt) = list_runtime(count);
        reports.push(measure(
            &format!("list {count} drag constant"),
            &mut rt,
            120,
            |rt| {
                rt.state.resize_column("size", 100.0);
                rt.invalidate();
            },
        ));
        let tick = std::cell::Cell::new(0usize);
        reports.push(measure(
            &format!("list {count} drag alternate"),
            &mut rt,
            120,
            |rt| {
                let width = if tick.get().is_multiple_of(2) {
                    100.0
                } else {
                    101.0
                };
                tick.set(tick.get() + 1);
                rt.state.resize_column("size", width);
                rt.invalidate();
            },
        ));
    }
    print(&reports);
}

// Copy and drag-out with every row selected: resolving each selected id with a linear
// find over the listing makes both quadratic in the row count.
//
// Run with:
// cargo test --release perf_copy_selection_large -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_copy_selection_large() {
    let (_dir, mut rt) = list_runtime(20_000);
    rt.state.listing.select_all();
    assert_eq!(rt.state.listing.len(), 20_000);
    assert_eq!(rt.state.listing.selection_len(), 20_000);
    let pressed = rt
        .state
        .listing
        .row_id(0)
        .expect("the first row")
        .to_owned();
    let mut tx = rune::Tx::default();
    for _ in 0..2 {
        rt.state.copy_selection(false, &mut tx);
        black_box(rt.state.drag_out_item(&pressed));
    }
    assert_eq!(
        rt.state.clipboard.as_ref().map(|c| c.paths.len()),
        Some(20_000),
        "copy_selection carries every selected row"
    );
    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        rt.state.copy_selection(false, &mut tx);
        black_box(&rt.state.clipboard);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_copy_selection_large copy_selection 20000 selected: {:.3} ms (median of 9)",
        samples[samples.len() / 2]
    );
    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        black_box(rt.state.drag_out_item(&pressed));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_copy_selection_large drag_out_item 20000 selected: {:.3} ms (median of 9)",
        samples[samples.len() / 2]
    );
}

// `is_cut` answers per row whether the held cut contains the row's path, and the table and
// grid ask it twice per row per frame (the memo version and the body): a 20k cut makes
// every visible row scan the clipboard Vec, in full when the window has browsed away from
// the folder the cut came from. The frame reports rebuild the real view 120 times; the
// direct passes time one full listing's worth of the same two asks per row.
//
// Run with:
// cargo test --release perf_is_cut_large -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_is_cut_large() {
    fn time_passes(app: &App, paths: &[PathBuf]) -> f64 {
        let mut samples = Vec::with_capacity(9);
        for _ in 0..9 {
            let at = Instant::now();
            for path in paths {
                black_box(app.is_cut(path));
                black_box(app.is_cut(path));
            }
            samples.push(at.elapsed().as_secs_f64() * 1e3);
        }
        median(&mut samples)
    }

    let (dir, mut rt) = list_runtime(20_000);
    rt.state.listing.select_all();
    let mut tx = rune::Tx::default();
    rt.state.copy_selection(true, &mut tx);
    assert_eq!(
        rt.state.clipboard.as_ref().map(|c| (c.cut, c.paths.len())),
        Some((true, 20_000)),
        "select-all + cut holds every row"
    );
    let hit_paths: Vec<PathBuf> = (0..rt.state.listing.len())
        .filter_map(|i| rt.state.listing.row(i).map(|entry| entry.path.clone()))
        .collect();
    assert_eq!(hit_paths.len(), 20_000);
    assert!(rt.state.is_cut(&hit_paths[0]) && rt.state.is_cut(&hit_paths[19_999]));

    // Real frames in the folder the cut came from: visible rows hit the held cut.
    let mut reports = vec![measure(
        "cut held, source folder (hit)",
        &mut rt,
        120,
        Runtime::invalidate,
    )];
    let hit_ms = time_passes(&rt.state, &hit_paths);
    println!("perf_is_cut_large hit all rows x2 asks: {hit_ms:.3} ms per pass (median of 9)");

    // Navigated away: a same-sized folder whose rows all miss the held cut, so every ask
    // scans the whole clipboard on the unfixed code.
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    for i in 0..20_000 {
        std::fs::write(elsewhere.join(format!("file{i:02}.txt")), "x").unwrap();
    }
    rt.state.navigate(elsewhere);
    rt.state.settle_scan();
    rt.frame(0.0);
    assert_eq!(rt.state.listing.len(), 20_000);
    assert!(
        rt.state.clipboard.as_ref().is_some_and(|c| c.cut),
        "the cut is still held from the other folder"
    );
    let miss_paths: Vec<PathBuf> = (0..rt.state.listing.len())
        .filter_map(|i| rt.state.listing.row(i).map(|entry| entry.path.clone()))
        .collect();
    assert_eq!(miss_paths.len(), 20_000);
    assert!(!rt.state.is_cut(&miss_paths[0]));
    reports.push(measure(
        "cut held, browsed away (miss)",
        &mut rt,
        120,
        Runtime::invalidate,
    ));
    print(&reports);
    let miss_ms = time_passes(&rt.state, &miss_paths);
    println!("perf_is_cut_large miss all rows x2 asks: {miss_ms:.3} ms per pass (median of 9)");
}

// Copy Names and Copy Path with every row selected: cloning every selected id
// and resolving each one with a linear find over the listing made both
// quadratic in the row count.
//
// Run with:
// cargo test --release perf_copy_names -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_copy_names() {
    let (_dir, mut rt) = list_runtime(20_000);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.state.listing.select_all();
    assert_eq!(rt.state.listing.len(), 20_000);
    assert_eq!(rt.state.listing.selection_len(), 20_000);
    // The old semantics, spelled out: selected ids in view order, each resolved
    // back to its row, names and paths joined with "\n".
    let expected_names = rt
        .state
        .selected_ids()
        .iter()
        .filter_map(|id| rt.state.entry_name(id).map(str::to_owned))
        .collect::<Vec<_>>()
        .join("\n");
    let expected_paths = rt
        .state
        .selected_ids()
        .iter()
        .filter_map(|id| rt.state.listing.find(id))
        .map(|entry| {
            let path = rt.state.copied_path(&entry.path);
            #[cfg(not(target_os = "windows"))]
            let text = App::short_path(&path);
            #[cfg(target_os = "windows")]
            let text = path.display().to_string();
            text
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(expected_names.lines().count(), 20_000);
    assert_eq!(expected_paths.lines().count(), 20_000);
    rt.update(|app, tx| app.copy_names(tx));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    assert_eq!(
        clipboard.text().map(|t| t.to_string()),
        Some(expected_names),
        "copy-names carries every selected name in view order"
    );
    rt.update(|app, tx| app.copy_paths(tx));
    for _ in 0..4 {
        rt.frame(0.05);
    }
    assert_eq!(
        clipboard.text().map(|t| t.to_string()),
        Some(expected_paths),
        "copy-paths carries every selected path in view order"
    );
    let mut tx = rune::Tx::default();
    for _ in 0..2 {
        rt.state.copy_names(&mut tx);
        rt.state.copy_paths(&mut tx);
    }
    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        rt.state.copy_names(&mut tx);
        black_box(&tx);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_copy_names copy_names 20000 selected: {:.3} ms (median of 9)",
        samples[samples.len() / 2]
    );
    let mut samples = Vec::with_capacity(9);
    for _ in 0..9 {
        let at = Instant::now();
        rt.state.copy_paths(&mut tx);
        black_box(&tx);
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "perf_copy_names copy_paths 20000 selected: {:.3} ms (median of 9)",
        samples[samples.len() / 2]
    );
}
