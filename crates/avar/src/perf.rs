//! Idle-poll cost: what one frame's poll pays when nothing is happening.
//!
//! Ignored by default. Run with:
//!
//! ```sh
//! env -u AVAR_TERM_STATS cargo test --release -p avar perf_poll -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `-u` unsets the variable rather than setting it empty: an empty
//! `AVAR_TERM_STATS=` still counts as set (the window checks
//! `var_os(...).is_some()`), so it would turn the stats gate on. The bench
//! itself never mutates the environment; it assumes the variable is unset.
//!
//! Headless: `Window::start()` leaves `wake` unset, and closing every pane
//! leaves poll with no shell to drain and no GPU work, so the numbers are
//! the poll's own overhead (the stats gate and the scroll-area walk).

use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Tx, Waker};

use crate::{Window, poll, setup};

const ITERS: usize = 200_000;

/// A window with nothing to drain, and the stats clock already past due, so
/// every poll runs the stats gate the way a long-idle window's does. Assumes
/// `AVAR_TERM_STATS` is unset (see the module doc for the run command); the
/// bench does not mutate the environment to arrange that.
fn idle_window() -> (Window, Tx) {
    let mut window = Window::start();
    if let Some(id) = window.tabs.active_id()
        && let Some(panes) = window.tabs.panes_mut(id)
    {
        panes.close_all();
    }
    window.logged = Instant::now() - Duration::from_secs(2);
    (window, Tx::default())
}

fn time_poll(label: &str, window: &mut Window, tx: &mut Tx) {
    for _ in 0..1_000 {
        black_box(poll(window, 0.0, tx));
    }
    let at = Instant::now();
    let mut redraw = false;
    for i in 0..ITERS {
        redraw |= poll(window, i as f64 / 60.0, tx);
    }
    black_box(redraw);
    let per_iter = at.elapsed().as_secs_f64() * 1e9 / ITERS as f64;
    println!("{label}: {per_iter:.1} ns/iter");
}

#[test]
#[ignore = "perf bench: env -u AVAR_TERM_STATS cargo test --release -p avar perf_poll -- --ignored --nocapture --test-threads=1"]
fn perf_poll_idle_stats_off() {
    let (mut window, mut tx) = idle_window();
    time_poll("poll idle, stats off", &mut window, &mut tx);
}

#[test]
#[ignore = "perf bench: env -u AVAR_TERM_STATS cargo test --release -p avar perf_poll -- --ignored --nocapture --test-threads=1"]
fn perf_poll_idle_with_areas() {
    let (mut window, mut tx) = idle_window();
    for key in ["command-scroll", "keybind-scroll", "settings-scroll"] {
        window.areas.offset_cell(key);
    }
    time_poll("poll idle, 3 scroll areas", &mut window, &mut tx);
}

/// How many fresh windows the startup bench times: enough for a median that
/// one slow first run cannot move.
const STARTUP_SAMPLES: usize = 21;

/// The window the app opens at (`AppSpec::new` in `main.rs`), and so the rect
/// a first layout hands the opening pane.
const STARTUP_RECT: [f32; 4] = [0.0, 0.0, 1180.0, 760.0];

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

/// Ends a fresh window's shells, so the next sample starts no shell on top of
/// the last one's.
fn kill_shells(window: &mut Window) {
    if let Some(id) = window.tabs.active_id()
        && let Some(panes) = window.tabs.panes_mut(id)
    {
        panes.close_all();
    }
}

/// One start-only sample, in milliseconds: `Window::start()` and nothing else —
/// no setup, no poll, so no shell is ever spawned.
fn start_only_sample() -> f64 {
    let at = Instant::now();
    let window = Window::start();
    let elapsed = at.elapsed().as_secs_f64() * 1e3;
    black_box(&window);
    elapsed
}

/// One full startup sample, in milliseconds: `Window::start()`, `setup` with a
/// dummy waker, then polls until the focused pane's frame holds the grid the
/// laid-out rect asks for. The layout lands after the first poll, the way a
/// first frame's view build lands it after that frame's poll, so the sample
/// covers whatever the shell spawns at and the resize to its real size when
/// that turns out not to be it. The shell is killed before returning.
fn startup_sample() -> f64 {
    let wake: Waker = Arc::new(|| {});
    let at = Instant::now();
    let mut window = Window::start();
    setup(&mut window, wake);
    let mut tx = Tx::default();
    let mut expected = None;
    let mut reached = false;
    for _ in 0..200 {
        black_box(poll(&mut window, 0.0, &mut tx));
        if expected.is_none()
            && let Some(term) = window.tabs.focused_mut()
        {
            rune_tty::layout_screen(term, STARTUP_RECT);
            expected = Some(term.grid_size());
        }
        if let (Some(want), Some(term)) = (expected, window.tabs.focused())
            && (term.frame.cols, term.frame.rows) == want
        {
            reached = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let elapsed = at.elapsed().as_secs_f64() * 1e3;
    kill_shells(&mut window);
    assert!(
        reached,
        "the pane reached its laid-out size: expected {expected:?}, frame is {:?}, \
         error is {:?}",
        window
            .tabs
            .focused()
            .map(|term| (term.frame.cols, term.frame.rows)),
        window.tabs.focused().and_then(|term| term.error.as_deref()),
    );
    elapsed
}

/// What opening the window costs against what the first frames add: spawning
/// the shell (and, when it spawns before layout, resizing it to the real size
/// with the forced readback that takes). Fresh windows throughout, so no
/// sample reuses another's shell or fonts lock-in.
///
/// ```sh
/// env -u AVAR_TERM_STATS cargo test --release -p avar perf_startup -- --ignored --nocapture --test-threads=1
/// ```
#[test]
#[ignore = "perf bench: env -u AVAR_TERM_STATS cargo test --release -p avar perf_startup -- --ignored --nocapture --test-threads=1"]
fn perf_startup_to_real_size() {
    // The polls measure the mono font, which needs the text system the app
    // would have installed: the bundled faces, as in the pane's own bench.
    let _fonts = rune::text::with_fonts(rune_tty::FONTS, rune_theme_opencode::FAMILIES);
    let mut start_only = Vec::with_capacity(STARTUP_SAMPLES);
    for _ in 0..STARTUP_SAMPLES {
        start_only.push(start_only_sample());
    }
    let mut to_real_size = Vec::with_capacity(STARTUP_SAMPLES);
    for _ in 0..STARTUP_SAMPLES {
        to_real_size.push(startup_sample());
    }
    let start_only = median_ms(&mut start_only);
    let to_real_size = median_ms(&mut to_real_size);
    println!("startup start-only: median {start_only:.3} ms (n={STARTUP_SAMPLES})");
    println!(
        "startup start+setup+polls to real size: median {to_real_size:.3} ms (n={STARTUP_SAMPLES})"
    );
    println!(
        "startup first-poll-and-resize delta: median {:.3} ms",
        to_real_size - start_only
    );
}
