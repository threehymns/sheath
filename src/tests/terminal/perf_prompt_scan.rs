//! The typed-echo arm of the prompt probe bench, in its own module: `perf.rs`
//! is over the pre-commit size limit, so the new scenario lives here rather
//! than splitting that file inside a perf change.

use std::time::Instant;

use rune_tty::engine::Engine;

fn stats(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
    )
}

/// A full 200x72 screen of finished lines with the cursor on an empty marked
/// prompt on the last row, so a cursor scan walks every row above it.
fn bottom_prompt(cols: u16, rows: u16) -> String {
    let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
    let mut fixture = String::from("\x1b[2J\x1b[H");
    for row in 0..rows - 1 {
        let text: String = format!("{row:>4} {}", body.repeat(4))
            .chars()
            .take(cols as usize - 1)
            .collect();
        fixture.push_str(&text);
        fixture.push_str("\r\n");
    }
    fixture.push_str("\x1b]133;A\x07$ \x1b]133;B\x07");
    fixture
}

/// What a keystroke echo pays in `sync_prompt` once the pane already knows
/// input was typed at the marked prompt (`input_since_prompt` set by
/// `write`), against the control where nothing was typed and the scan must
/// run. Two readings per arm on the same 200x72 cursor-at-bottom fixture:
/// `at_prompt` alone (the `sync_prompt` scan in isolation), and one fed echo
/// byte per timed iteration (`feed` runs the same `sync_prompt` a changed
/// drain does), re-fixtured between batches of 100 outside the timed region
/// so the echo never wraps off the prompt row.
#[test]
#[ignore]
fn perf_prompt_probe_typed_echo() {
    fn reset(engine: &mut Engine, fixture: &str, typed: bool) {
        engine.feed(fixture.as_bytes());
        if typed {
            engine.write(b"x");
            engine.feed(b"x");
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (200u16, 72u16);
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
    let fixture = bottom_prompt(cols, rows);
    for typed in [false, true] {
        let label = if typed {
            "typed echo, input_since_prompt=true"
        } else {
            "control empty prompt, input_since_prompt=false"
        };
        reset(&mut engine, &fixture, typed);
        assert_eq!(
            engine.at_prompt(),
            !typed,
            "the fixture is at an empty prompt only in the control arm: {label}"
        );
        for _ in 0..50 {
            std::hint::black_box(engine.at_prompt());
        }
        let mut sync_samples = Vec::with_capacity(1_000);
        for _ in 0..1_000 {
            let at = Instant::now();
            std::hint::black_box(engine.at_prompt());
            sync_samples.push(at.elapsed().as_secs_f64() * 1e6);
        }
        let (median, p95) = stats(sync_samples);
        println!(
            "prompt sync_prompt via at_prompt ({cols}x{rows}, {label}): \
             median {median:.3} us, p95 {p95:.3} us"
        );

        reset(&mut engine, &fixture, typed);
        let mut echo_samples = Vec::with_capacity(1_000);
        for _ in 0..10 {
            for _ in 0..100 {
                let at = Instant::now();
                engine.feed(b"e");
                echo_samples.push(at.elapsed().as_secs_f64() * 1e6);
            }
            reset(&mut engine, &fixture, typed);
        }
        assert_eq!(
            engine.at_prompt(),
            !typed,
            "the fixture survives the echo batches only in the control arm: {label}"
        );
        let (median, p95) = stats(echo_samples);
        println!(
            "prompt sync_prompt via feed echo ({cols}x{rows}, {label}): \
             median {median:.3} us, p95 {p95:.3} us"
        );
    }
    engine.kill();
}
