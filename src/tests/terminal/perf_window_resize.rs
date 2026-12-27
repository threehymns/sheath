//! The window-resize counterpart of `perf::perf_terminal_resize`: the same alternating
//! sizes per poll, but with no grip drag begun — the stream an OS window drag produces,
//! where only the layout changes between polls. Kept in its own module so the bench can
//! land (and cherry-pick onto a baseline) without touching the larger perf module.

use std::time::Instant;

fn stats(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
    )
}

/// An OS window drag at display rate over a deep scrollback: every resize event lays the
/// screen out at a new size and the frame loop polls and repaints, alternating 140x14 with
/// a fullscreen 274x72 so each event crosses cells, against 30,000 long lines of history
/// the grid must reflow. No drag is begun, so nothing but the resize throttle itself (see
/// rune-tty's `resize.rs`) stands between the event stream and a reflow per event: a
/// coalesced stream applies the resize at most a few times in the loop, not once per
/// event, and the final size still lands once the stream settles.
#[test]
#[ignore]
fn perf_terminal_window_resize() {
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
        for _ in 0..5000 {
            if pane.drain(Some(&wake), theme).redraw {
                idle = 0;
            } else {
                idle += 1;
                if idle >= 3 {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    settle(&mut pane);
    // Deep scrollback of lines long enough to wrap at 140 columns and unwrap at 274, so
    // every reflow rewrites the history it crosses instead of only the viewport.
    let long = "a".repeat(160);
    pane.paste(&format!(
        "awk 'BEGIN{{s=\"{long}\";for(i=0;i<30000;i++)print s}}'\n"
    ));
    settle(&mut pane);
    std::hint::black_box(pane.picture(2.0, palette));

    // No begin_drag: this is the OS window resizing under the pane, poll after poll.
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
        "terminal window resize 140x14<->274x72 (poll+picture per event, deep scrollback): median {median:.3} ms, p95 {p95:.3} ms"
    );

    // The stream has settled at the last rect laid out (140x14): past the coalesce
    // interval the final size must land, throttled or not.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let mut landed = false;
    for _ in 0..200 {
        pane.drain(Some(&wake), theme);
        if pane.frame.cols == 140 {
            landed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        landed,
        "the final size lands after the stream settles, got {} cols",
        pane.frame.cols
    );
}
