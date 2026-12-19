//! The idle poll's cost: what a pane pays per frame when the shell has written nothing new.
//! Animation-only frames (a cursor blink, a smooth scroll, a spring settle) still poll the
//! terminal, so this times the engine drain and the pane poll with their queues empty, after
//! the shell's prompt has settled. Run in release with
//! `cargo test --release --features terminal perf_terminal_idle_drain -- --ignored --nocapture --test-threads=1`
//! (the root crate's `terminal` feature is off by default, and this module follows it);
//! reports measurements, not a timing threshold.

use std::time::Instant;

use rune_tty::Terminal;
use rune_tty::engine::Engine;

fn stats(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
    )
}

#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_terminal_idle_drain() {
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let theme = rune_tty::theme(true);
    let (cols, rows) = (140u16, 14u16);

    // The engine on its own: the drain a pane poll ends in.
    let mut engine = Engine::spawn(
        dir.path(),
        cols,
        rows,
        (8.0, 16.0),
        2.0,
        theme,
        wake.clone(),
    )
    .unwrap();
    let mut settled = false;
    for _ in 0..500 {
        if !engine.drain() {
            settled = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(settled, "the engine settles to an idle drain");
    for _ in 0..100 {
        std::hint::black_box(engine.drain());
    }
    let mut engine_idle = Vec::with_capacity(1_000);
    for _ in 0..1_000 {
        let at = Instant::now();
        std::hint::black_box(engine.drain());
        engine_idle.push(at.elapsed().as_secs_f64() * 1e6);
    }
    let (em, ep) = stats(engine_idle);
    println!("engine idle drain {cols}x{rows}: median {em:.3} us, p95 {ep:.3} us");
    engine.kill();

    // The pane on top of its engine: the poll the frame loop actually runs per frame.
    // layout_screen insets the screen's padding (6 pt a side) from the rect it is given.
    let rect = [
        0.0,
        0.0,
        f32::from(cols) * 8.0 + 12.0,
        f32::from(rows) * 16.0,
    ];
    let mut pane = Terminal::new();
    pane.cell = 8.0;
    pane.line = 16.0;
    rune_tty::layout_screen(&mut pane, rect);
    pane.open(dir.path().to_path_buf());
    let mut settled = false;
    for _ in 0..500 {
        if !pane.drain(Some(&wake), theme).redraw {
            settled = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(settled, "the pane settles to an idle poll");
    for _ in 0..100 {
        std::hint::black_box(pane.drain(Some(&wake), theme).redraw);
    }
    let mut pane_idle = Vec::with_capacity(1_000);
    for _ in 0..1_000 {
        let at = Instant::now();
        std::hint::black_box(pane.drain(Some(&wake), theme).redraw);
        pane_idle.push(at.elapsed().as_secs_f64() * 1e6);
    }
    let (pm, pp) = stats(pane_idle);
    println!("pane idle poll {cols}x{rows}: median {pm:.3} us, p95 {pp:.3} us");
    pane.close();
}
