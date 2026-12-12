//! Idle-poll cost: what one frame's poll pays when nothing is happening.
//!
//! Ignored by default. Run with:
//!
//! ```sh
//! cargo test --release -p avar perf_poll -- --ignored --nocapture
//! ```
//!
//! Headless: `Window::start()` leaves `wake` unset, and closing every pane
//! leaves poll with no shell to drain and no GPU work, so the numbers are
//! the poll's own overhead (the stats gate and the scroll-area walk).

use std::hint::black_box;
use std::time::{Duration, Instant};

use rune::Tx;

use crate::{Window, poll};

const ITERS: usize = 200_000;

/// A window with nothing to drain, and the stats clock already past due, so
/// every poll runs the stats gate the way a long-idle window's does.
fn idle_window() -> (Window, Tx) {
    std::env::remove_var("AVAR_TERM_STATS");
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
#[ignore = "perf bench: cargo test --release -p avar perf_poll -- --ignored --nocapture"]
fn perf_poll_idle_stats_off() {
    let (mut window, mut tx) = idle_window();
    time_poll("poll idle, stats off", &mut window, &mut tx);
}

#[test]
#[ignore = "perf bench: cargo test --release -p avar perf_poll -- --ignored --nocapture"]
fn perf_poll_idle_with_areas() {
    let (mut window, mut tx) = idle_window();
    for key in ["command-scroll", "keybind-scroll", "settings-scroll"] {
        window.areas.offset_cell(key);
    }
    time_poll("poll idle, 3 scroll areas", &mut window, &mut tx);
}
