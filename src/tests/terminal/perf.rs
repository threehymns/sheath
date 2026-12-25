use std::time::Instant;

use rune::{Key, KeyEvent, Mods, Runtime};

use crate::app::App;
use crate::tests::helpers::{app, fixture, long_folder, runtime};
use rune_tty::engine::Engine;
use rune_tty::grid::{Frame, Line, Pen, Run};

use super::perf_search::stats;

/// A screen of mixed weight and colour: what `cargo build` output looks like.
fn vt_screen(rows: usize, cols: usize) -> String {
    let mut out = String::new();
    let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
    for row in 0..rows {
        let text: String = body.repeat(cols / body.len() + 1);
        out.push_str(&format!(
            "\x1b[3{}m{row:>4}\x1b[0m \x1b[1mcompiling\x1b[0m {}\x1b[0m\r\n",
            row % 8,
            &text[..cols.saturating_sub(24)]
        ));
    }
    out
}

fn styled_frame(rows: usize, cols: usize) -> Frame {
    let mut frame = Frame {
        cols: cols as u16,
        rows: rows as u16,
        ..Frame::default()
    };
    let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
    for row in 0..rows {
        let text: String = format!("{row:>4} {}", body.repeat(cols / body.len() + 2));
        let text: String = text.chars().take(cols).collect();
        let mut line = Line {
            text,
            ..Line::default()
        };
        if line.text.len() > 6 {
            line.runs.push(Run {
                start: 0,
                end: 4,
                cols: (0, 4),
                pen: Pen {
                    bold: true,
                    ..Pen::default()
                },
            });
            line.runs.push(Run {
                start: 5,
                end: line.text.len(),
                cols: (5, line.text.chars().count() as u16),
                pen: Pen::default(),
            });
        }
        frame.lines.push(line);
    }
    frame.cursor = Some((6, rows as u16 - 1));
    frame
}

/// Restores `SHELL` when a benchmark that set it ends, panic included.
struct ShellGuard {
    prior: Option<std::ffi::OsString>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl ShellGuard {
    fn set(script: &std::path::Path) -> Self {
        static SHELL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let lock = SHELL.lock().unwrap_or_else(|err| err.into_inner());
        let prior = std::env::var_os("SHELL");
        // SAFETY: the lock serializes the benchmarks that change `SHELL`, and the guard
        // restores the previous value on drop.
        unsafe { std::env::set_var("SHELL", script) };
        Self { prior, _lock: lock }
    }
}

impl Drop for ShellGuard {
    fn drop(&mut self) {
        match &self.prior {
            // SAFETY: the guard holds the lock that serializes `SHELL` changes.
            Some(value) => unsafe { std::env::set_var("SHELL", value) },
            // SAFETY: the guard holds the lock that serializes `SHELL` changes.
            None => unsafe { std::env::remove_var("SHELL") },
        }
    }
}

/// Times the pane's own frames on `rt` with a prepared screen: idle frames, and frames with
/// one row changing (a keystroke echo). `label` names the window in the printed lines.
fn terminal_frame_bench(label: &str, rt: &mut Runtime<App>) {
    rt.state.term.show_for_test(styled_frame(14, 140));
    rt.frame(0.0);
    let mut idle = Vec::new();
    for _ in 0..120 {
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        idle.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let mut typing = Vec::new();
    for i in 0..120 {
        let last = rt.state.term.frame.lines.len() - 1;
        rt.state.term.frame.lines[last].text = format!("{i:>4} compiled sheath in 1.2s");
        rt.invalidate();
        let at = Instant::now();
        rt.frame(1.0 / 60.0);
        typing.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let (im, ip) = stats(idle);
    let (tm, tp) = stats(typing);
    println!("{label} idle frame: median {im:.3} ms, p95 {ip:.3} ms");
    println!("{label} one-row frame: median {tm:.3} ms, p95 {tp:.3} ms");
}

/// The grid rebuild on its own: a real parser, a real screen, and the read back into lines.
/// `one line` rewrites the top row, which is what a keystroke echo costs.
#[test]
#[ignore]
fn perf_terminal_grid() {
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (140u16, 14u16);
    let mut engine = Engine::spawn(
        dir.path(),
        cols,
        rows,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .unwrap();
    engine.feed(vt_screen(rows as usize, cols as usize).as_bytes());

    // The pane's own path: one frame reused, so this is the read back and not an allocation
    // per row.
    let mut frame = rune_tty::grid::Frame::default();
    let mut full = Vec::new();
    let screen = vt_screen(rows as usize, cols as usize);
    for _ in 0..200 {
        engine.feed(screen.as_bytes());
        let at = Instant::now();
        engine.fill(&mut frame);
        full.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&frame);
    }
    let mut echo = Vec::new();
    for i in 0..200 {
        engine.feed(format!("\x1b[1;1H\x1b[36mcompiled {i}\x1b[0m").as_bytes());
        let at = Instant::now();
        engine.fill(&mut frame);
        echo.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&frame);
    }
    // An idle drain is what a pane pays per frame when nothing new arrived: the shells's bytes
    // are all parsed, and the frame loop still asks whether anything moved.
    let mut idle = Vec::new();
    for _ in 0..200 {
        let at = Instant::now();
        std::hint::black_box(engine.drain());
        idle.push(at.elapsed().as_secs_f64() * 1e6);
    }
    let idle = {
        idle.sort_by(f64::total_cmp);
        idle
    };
    let (fm, fp) = stats(full);
    let (em, ep) = stats(echo);
    println!("grid whole screen {cols}x{rows}: median {fm:.3} ms, p95 {fp:.3} ms");
    println!("grid one line changed: median {em:.3} ms, p95 {ep:.3} ms");
    println!(
        "drain idle: median {:.3} us, p95 {:.3} us",
        idle[idle.len() / 2],
        idle[(idle.len() as f64 * 0.95) as usize]
    );
}

/// The commit the pane costs on top of the browser: idle, and with one row changing (a
/// keystroke echo). The folder is small so the terminal is what the frame is made of.
#[test]
#[ignore]
fn perf_terminal_commit() {
    let dir = fixture();
    let mut rt: Runtime<App> = runtime(app(&dir));
    terminal_frame_bench("terminal", &mut rt);

    // A key that reaches the shell: the encode path alone, without the PTY round trip.
    // `show_for_test` leaves the pane without an engine, so start a real shell first: the
    // key only reaches the terminal's encoder when there is one behind the pane.
    crate::app::setup(&mut rt.state, std::sync::Arc::new(|| {}) as rune::Waker);
    rt.state.term.close();
    rt.state.term.open(dir.path().to_path_buf());
    rt.frame(0.0);
    assert!(
        rt.state.term.has_session(),
        "the key loop needs a shell behind the pane"
    );
    let at = Instant::now();
    for _ in 0..1_000 {
        rt.key(KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods::default(),
        });
    }
    println!(
        "key routed to the shell (encode only): {:.4} ms each",
        at.elapsed().as_secs_f64() * 1e3 / 1_000.0
    );
    rt.state.term.close();
}

/// A frame the pane draws with nothing new from the shell: the fractional step of a smooth
/// scroll, the frame after a blink, a view build that only moved a hover. The grid is read back
/// into the same frame the raster streams, so this is the whole cost of that frame at this level.
#[test]
#[ignore]
fn perf_terminal_unchanged_frame() {
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (140u16, 14u16);
    let mut engine = Engine::spawn(
        dir.path(),
        cols,
        rows,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .unwrap();
    engine.feed(vt_screen(rows as usize, cols as usize).as_bytes());
    let mut frame = Frame::default();
    engine.fill(&mut frame);
    // The fractional scroll the pane asks for on every wheel notch: the overscan rows are
    // already read, so the edges are a no-op and only the readback is left.
    engine.ensure_edges(true);
    engine.fill(&mut frame);
    let mut samples = Vec::new();
    for _ in 0..500 {
        let at = Instant::now();
        engine.ensure_edges(true);
        engine.fill(&mut frame);
        samples.push(at.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(&frame);
    }
    let (median, p95) = stats(samples);
    println!(
        "unchanged frame {cols}x{rows} (a smooth scroll): median {median:.1} us, p95 {p95:.1} us"
    );
}

/// The pane against the heaviest thing a program can draw: a full-screen video player, on a real PTY,
/// through the same parse, readback and raster the app runs every frame. The demo is started as
/// the pane's shell, so its capability queries are answered by the engine the way they are for a
/// real terminal. Reports the frame rate the pane sustains while the demo runs, and where the
/// time went.
#[test]
#[ignore]
fn perf_video_stream() {
    use rune_tty::raster::Palette;

    if std::env::var_os("PERF_COMMAND").is_none() {
        eprintln!("set PERF_COMMAND to the video player and its arguments");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("demo");
    std::fs::write(&script, "#!/bin/sh\nexec $PERF_COMMAND\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // The pane starts `$SHELL` with no arguments, so the demo script is the shell for this run.
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    // The pane's own size, so the same demo can be measured at a few grid sizes: PERF_COLS and
    // PERF_ROWS override it for a run that asks how throughput scales.
    let dim = |name: &str, default: u16| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let (cols, rows) = (dim("PERF_COLS", 180), dim("PERF_ROWS", 48));
    let mut engine = {
        let _shell = ShellGuard::set(&script);
        Engine::spawn(
            root.path(),
            cols,
            rows,
            (8.0, 16.0),
            2.0,
            rune_tty::theme(true),
            wake,
        )
        .expect("an engine")
    };

    let palette = Palette {
        bg: rune_tty::raster::rgb(rune_theme_opencode::kit(true).c.bg_base),
        selection: rune_tty::raster::rgb(rune_theme_opencode::kit(true).c.text_accent),
        search: rune_tty::raster::rgb(rune_theme_opencode::kit(true).c.text_accent),
    };
    let mut frame = Frame::default();
    // The image cache belongs to the terminal that streams it, so the bench paints through one
    // and swaps the live frame in and out of it.
    let mut screen = rune_tty::Terminal::new();
    screen.show_for_test(Frame::default());

    // The first fill composes the whole image; every later one diffs against it, as in the app.
    engine.drain();
    engine.fill(&mut frame);
    let start = Instant::now();
    let deadline = start + std::time::Duration::from_secs(20);
    // Only frames with new content are built, the way the app's poll builds one per wake.
    let mut drawn = 0u64;
    let mut changed_frames = 0u64;
    let mut parse = std::time::Duration::ZERO;
    let mut readback = std::time::Duration::ZERO;
    let mut raster = std::time::Duration::ZERO;
    let mut spans: Vec<f64> = Vec::new();
    let mut last_parsed = engine.stats().parsed;
    let mut last_report = start;
    let mut last_image = 0u32;
    let mut image_changes = 0u64;
    // PERF_PACED runs the loop the way the app's frame loop does: one poll per display frame,
    // so the parse budget is a share of the wall clock instead of the whole of it.
    let paced = std::env::var("PERF_PACED").is_ok();
    let frame_time = std::time::Duration::from_secs_f64(1.0 / 60.0);
    let pace = |at: Instant| {
        if paced {
            let spent = at.elapsed();
            if spent < frame_time {
                std::thread::sleep(frame_time - spent);
            }
        }
    };
    while Instant::now() < deadline && !engine.shell_exited() {
        let at = Instant::now();
        let changed = engine.drain();
        let after_drain = Instant::now();
        if !changed {
            if paced {
                pace(at);
            } else {
                std::thread::yield_now();
            }
            continue;
        }
        changed_frames += 1;
        engine.fill(&mut frame);
        let after_fill = Instant::now();
        std::mem::swap(&mut screen.frame, &mut frame);
        std::hint::black_box(screen.picture(2.0, palette));
        std::mem::swap(&mut screen.frame, &mut frame);
        let after_picture = Instant::now();
        parse += after_drain - at;
        readback += after_fill - after_drain;
        raster += after_picture - after_fill;
        spans.push(after_picture.duration_since(at).as_secs_f64() * 1e3);
        drawn += 1;
        if let Some(placement) = frame.images.first()
            && placement.image != last_image
        {
            last_image = placement.image;
            image_changes += 1;
        }
        if last_report.elapsed() >= std::time::Duration::from_secs(1) {
            last_report = Instant::now();
            let stats = engine.stats();
            let image = frame.images.first().map(|p| {
                format!(
                    "{}x{} -> {}x{} pt, {}x{} px source",
                    p.data.width, p.data.height, p.w, p.h, p.source[2], p.source[3]
                )
            });
            println!(
                "{:>5.1}s: {:.1} frames/s drawn, {} image changes, image {:?}, {} MiB parsed/s, {} KiB queued, lag {:?}",
                start.elapsed().as_secs_f64(),
                drawn as f64 / start.elapsed().as_secs_f64(),
                image_changes,
                image,
                (stats.parsed - last_parsed) >> 20,
                stats.queued >> 10,
                stats.lag
            );
            last_parsed = stats.parsed;
        }
        pace(at);
    }
    if std::env::var("PERF_DUMP").is_ok() {
        for line in &frame.lines {
            println!("| {}", line.text);
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let stats = engine.stats();
    if drawn == 0 {
        println!(
            "a full-screen video player {cols}x{rows}: no frames drawn in {elapsed:.2}s ({} MiB parsed, {} KiB still queued)",
            stats.parsed >> 20,
            stats.queued >> 10
        );
        return;
    }
    spans.sort_by(f64::total_cmp);
    let pct = |f: f64| spans[((spans.len() - 1) as f64 * f) as usize];
    println!(
        "a full-screen video player {cols}x{rows}: {drawn} drawn frames ({changed_frames} changed) in {elapsed:.2}s — {:.1} fps",
        drawn as f64 / elapsed
    );
    println!(
        "  frame p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms",
        pct(0.5),
        pct(0.95),
        spans[spans.len() - 1]
    );
    println!(
        "  parse {:.2} ms/frame, readback {:.2} ms/frame, raster {:.2} ms/frame",
        parse.as_secs_f64() * 1e3 / drawn as f64,
        readback.as_secs_f64() * 1e3 / drawn as f64,
        raster.as_secs_f64() * 1e3 / drawn as f64,
    );
    println!(
        "  {} MiB parsed total, {} KiB still queued, lag {:?}, {image_changes} video frames",
        stats.parsed >> 20,
        stats.queued >> 10,
        stats.lag
    );
}

/// A long folder beside the pane, to show what the terminal's frames cost on top of a list.
#[test]
#[ignore]
fn perf_terminal_beside_a_long_list() {
    let dir = long_folder(2_000);
    let mut rt: Runtime<App> = runtime(app(&dir));
    terminal_frame_bench("list+terminal", &mut rt);
}

/// How fast the pane takes plain bytes off the pty: the ceiling any program that streams a lot
/// of output runs into. A video frame through the kitty graphics protocol is megabytes, so this
/// is what decides how many of them the screen can show.
#[test]
#[ignore]
fn perf_pty_throughput() {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("flood");
    std::fs::write(
        &script,
        "#!/bin/sh\nhead -c 100000000 /dev/zero | tr '\\0' 'y'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let mut engine = {
        let _shell = ShellGuard::set(&script);
        Engine::spawn(
            root.path(),
            80,
            24,
            (8.0, 16.0),
            1.0,
            rune_tty::theme(true),
            wake,
        )
        .expect("an engine")
    };
    let start = Instant::now();
    let mut settled = 0;
    while start.elapsed() < std::time::Duration::from_secs(60) {
        if engine.drain() {
            settled = 0;
        } else if engine.shell_exited() && engine.stats().queued == 0 {
            settled += 1;
            if settled > 20 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let stats = engine.stats();
    let elapsed = start.elapsed().as_secs_f64();
    let mib = stats.parsed as f64 / (1024.0 * 1024.0);
    println!(
        "pty throughput: {mib:.1} MiB in {elapsed:.2}s — {:.1} MiB/s, {} KiB left queued",
        mib / elapsed,
        stats.queued >> 10
    );
}

/// What a navigation pays to ask whether the shell sits at an empty prompt: the pair
/// `follow_to` asks (`shell_input_ready` and `at_prompt`), and each on its own, on two
/// fixtures — a single empty marked prompt on the last row, and a screen of finished
/// prompts (each with typed input) above an empty last prompt, the shape a long-lived
/// shell actually presents. Nothing is written inside the timed loops, so each fixture
/// reads the same on every iteration.
#[test]
#[ignore]
fn perf_prompt_probe() {
    fn measure(engine: &mut Engine, ask: fn(&mut Engine) -> bool) -> (f64, f64) {
        let mut samples = Vec::new();
        for _ in 0..1_000 {
            let at = Instant::now();
            std::hint::black_box(ask(engine));
            samples.push(at.elapsed().as_secs_f64() * 1e6);
        }
        stats(samples)
    }

    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (80u16, 24u16);
    let mut engine = Engine::spawn(
        dir.path(),
        cols,
        rows,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .unwrap();
    let mut single = "\r\n".repeat((rows - 1) as usize);
    single.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
    let mut multi = String::new();
    for i in 0..rows - 1 {
        multi.push_str(&format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07cmd{i}\x1b]133;C\x07out\x1b]133;D;0\x07\r\n"
        ));
    }
    multi.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
    for (label, fixture) in [
        ("empty marked prompt on the last row", single),
        ("many prior prompts, empty last prompt", multi),
    ] {
        engine.feed(fixture.as_bytes());
        assert!(
            engine.shell_input_ready() && engine.at_prompt(),
            "the fixture is an empty marked prompt on the last row: {label}"
        );
        let (pair_median, pair_p95) =
            measure(&mut engine, |e| e.shell_input_ready() && e.at_prompt());
        let (shell_median, shell_p95) = measure(&mut engine, Engine::shell_input_ready);
        let (prompt_median, prompt_p95) = measure(&mut engine, Engine::at_prompt);
        println!(
            "prompt pair shell_input_ready+at_prompt ({cols}x{rows}, {label}): \
             median {pair_median:.1} us, p95 {pair_p95:.1} us"
        );
        println!(
            "prompt shell_input_ready alone ({label}): \
             median {shell_median:.1} us, p95 {shell_p95:.1} us"
        );
        println!(
            "prompt at_prompt alone ({label}): median {prompt_median:.1} us, \
             p95 {prompt_p95:.1} us"
        );
    }
    engine.kill();
}

/// Crossing a long OSC 8 link cell by cell: the span walk a hover asks for on every new
/// cell, timed against the same walk over a plain row.
#[test]
#[ignore]
fn perf_hyperlink_span() {
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (200u16, 10u16);
    let mut engine = Engine::spawn(
        dir.path(),
        cols,
        rows,
        (8.0, 16.0),
        2.0,
        rune_tty::theme(true),
        wake,
    )
    .unwrap();
    let link_text = "x".repeat(190);
    let fixture = format!(
        "\x1b[2J\x1b[H\x1b]8;;https://example.com/long-link\x1b\\{link_text}\x1b]8;;\x1b\\\r\nplain row"
    );
    // The fixture is fed again before every rep, outside the timed region, so a shell
    // prompt landing mid-bench cannot quietly turn the linked row plain.
    engine.feed(fixture.as_bytes());
    assert_eq!(engine.hyperlink_span((0, 0)), Some((0, 189)));
    let mut linked = Vec::new();
    for _ in 0..30 {
        engine.feed(fixture.as_bytes());
        let at = Instant::now();
        for col in 0..cols {
            std::hint::black_box(engine.hyperlink_span((col, 0)));
        }
        linked.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let mut plain = Vec::new();
    for _ in 0..30 {
        let at = Instant::now();
        for col in 0..cols {
            std::hint::black_box(engine.hyperlink_span((col, 1)));
        }
        plain.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let (lm, lp) = stats(linked);
    let (pm, pp) = stats(plain);
    println!(
        "hyperlink span crossing a 190-cell link row {cols}x{rows}: median {lm:.3} ms, p95 {lp:.3} ms"
    );
    println!(
        "hyperlink span crossing a plain row {cols}x{rows}: median {pm:.3} ms, p95 {pp:.3} ms"
    );
}

/// A grip drag at display rate: every move lays the screen out at a new size and the frame
/// loop polls and repaints, alternating 140x14 with a fullscreen 274x72 so each move crosses
/// cells. A coalesced drag would apply the resize and its repaint at most a few times in
/// the loop, not once per move.
#[test]
#[ignore]
fn perf_terminal_resize() {
    use rune_tty::Terminal;
    use rune_tty::raster::Palette;

    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let theme = rune_tty::theme(true);
    let kit = rune_theme_opencode::kit(true);
    let palette = Palette {
        bg: rune_tty::raster::rgb(kit.c.bg_base),
        selection: rune_tty::raster::rgb(kit.c.text_accent),
        search: rune_tty::raster::rgb(kit.c.text_accent),
    };
    // layout_screen insets the screen's padding (6 pt a side) from the rect it is given.
    let rect = |cols: u16, rows: u16| {
        [
            0.0,
            0.0,
            f32::from(cols) * 8.0 + 12.0,
            f32::from(rows) * 16.0,
        ]
    };
    let mut pane = Terminal::new();
    pane.cell = 8.0;
    pane.line = 16.0;
    rune_tty::layout_screen(&mut pane, rect(140, 14));
    pane.open(dir.path().to_path_buf());
    let settle = |pane: &mut Terminal| {
        let mut idle = 0;
        for _ in 0..500 {
            if pane.drain(Some(&wake), theme).redraw {
                idle = 0;
            } else {
                idle += 1;
                if idle >= 3 {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    settle(&mut pane);
    pane.paste("seq 1 200\n");
    settle(&mut pane);
    std::hint::black_box(pane.picture(2.0, palette));

    pane.begin_drag();
    let mut samples = Vec::new();
    for i in 0..120 {
        let (cols, rows) = if i % 2 == 0 { (274, 72) } else { (140, 14) };
        rune_tty::layout_screen(&mut pane, rect(cols, rows));
        let at = Instant::now();
        std::hint::black_box(pane.drain(Some(&wake), theme).redraw);
        std::hint::black_box(pane.picture(2.0, palette));
        samples.push(at.elapsed().as_secs_f64() * 1e3);
    }
    let (median, p95) = stats(samples);
    println!(
        "terminal resize drag 140x14<->274x72 (poll+picture per move): median {median:.3} ms, p95 {p95:.3} ms"
    );
}
