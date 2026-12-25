//! Terminal scrollback search: what a query, a walk to the next match and an idle fill
//! cost while the search field is open, on a screen big enough that a full readback of
//! every cell is the thing being avoided. Kept apart from `perf.rs`, which is over the
//! staged-size limit the pre-commit hook enforces.

use std::time::{Duration, Instant};

use rune_tty::engine::Engine;
use rune_tty::grid::Frame;

/// Median and p95 of the samples, sorted in place.
pub(super) fn stats(mut samples: Vec<f64>) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    (
        samples[samples.len() / 2],
        samples[(samples.len() as f64 * 0.95) as usize],
    )
}

fn has_current_match(frame: &Frame) -> bool {
    frame
        .lines
        .iter()
        .flat_map(|line| &line.matches)
        .any(|mark| mark.current)
}

/// Ends any search and settles a fresh one on the newest match, with a filled frame.
/// Re-applying the same needle keeps the old selection instead of resetting it, so a
/// rep that means "back to the newest match" has to end the search first.
fn settled_search(engine: &mut Engine, frame: &mut Frame) {
    engine.end_search();
    assert!(engine.search("needle"));
    engine.search_step(Duration::from_secs(5));
    engine.fill(frame);
}

/// A search over a 200x48 screen with scrollback above it: the query applied and read
/// back (one field keystroke), the walk to a match already on screen (one Enter), and
/// the fill an idle frame pays while the field stays open. The newest match sits on the
/// last row, so none of these move the viewport: each is the highlight-only change a
/// full readback used to be forced for.
#[test]
#[ignore]
fn perf_tty_search_full() {
    let dir = tempfile::tempdir().unwrap();
    let wake: rune::Waker = std::sync::Arc::new(|| {});
    let (cols, rows) = (200u16, 48u16);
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
    let mut screen = String::new();
    for row in 0..240usize {
        if row > 0 {
            screen.push_str("\r\n");
        }
        screen.push_str(&format!(
            "{row:>4} needle alpha needle beta {}",
            "x".repeat(80)
        ));
    }
    engine.feed(screen.as_bytes());
    assert!(
        engine.scrollback() >= 100,
        "240 lines at {rows} rows leave scrollback to search"
    );
    let mut frame = Frame::default();
    engine.fill(&mut frame);
    assert_eq!(frame.lines.len(), rows as usize);
    assert!(
        frame
            .lines
            .last()
            .is_some_and(|line| line.text.contains("needle")),
        "the last row is the newest line fed"
    );

    // Settle a completed search and a filled frame before anything is timed, so each
    // timed fill starts from the state an idle open field is in: rows read, no full
    // readback pending.
    settled_search(&mut engine, &mut frame);
    assert!(
        engine.search_count().is_some_and(|(total, _)| total >= 2),
        "the query found its matches"
    );
    assert!(
        has_current_match(&frame),
        "the newest match is marked current"
    );
    let settled_scroll = engine.scroll_position();

    // One field keystroke: the query applied and the frame read back. The search is
    // ended outside the timed region so each rep applies the query to a fresh matcher.
    for _ in 0..10 {
        engine.end_search();
        assert!(engine.search("needle"));
        engine.fill(&mut frame);
    }
    let mut query = Vec::new();
    for _ in 0..100 {
        engine.end_search();
        let at = Instant::now();
        assert!(engine.search("needle"));
        engine.fill(&mut frame);
        query.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&frame);
    }
    settled_search(&mut engine, &mut frame);
    assert!(
        has_current_match(&frame),
        "the query still marks a current match"
    );
    assert_eq!(
        engine.scroll_position(),
        settled_scroll,
        "the newest match never moved the viewport"
    );
    assert!(
        frame
            .lines
            .last()
            .is_some_and(|line| line.text.contains("needle")),
        "the rows survived the highlight-only fills"
    );
    let (qm, qp) = stats(query);
    println!(
        "search+fill {cols}x{rows} scrollback {}: median {qm:.3} ms, p95 {qp:.3} ms",
        engine.scrollback()
    );

    // One Enter to a match already on screen: put three matches on the last row alone,
    // so the next match after the newest is on that row whichever way the matcher
    // orders the columns, and reset to the newest match with a fresh search outside
    // the timed region.
    let last_row = format!(
        "\x1b[{rows};1Hneedle{}needle{}needle",
        "x".repeat(60),
        "y".repeat(60)
    );
    engine.feed(last_row.as_bytes());
    for _ in 0..5 {
        settled_search(&mut engine, &mut frame);
        assert!(engine.search_next(), "next walks to an older match");
        engine.fill(&mut frame);
    }
    let mut next = Vec::new();
    for _ in 0..100 {
        settled_search(&mut engine, &mut frame);
        let before = engine.scroll_position();
        let at = Instant::now();
        let moved = engine.search_next();
        engine.fill(&mut frame);
        next.push(at.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(&frame);
        assert!(moved, "next walks to an older match on the last row");
        assert_eq!(
            engine.scroll_position(),
            before,
            "the match was already on screen: the viewport did not move"
        );
        assert!(has_current_match(&frame), "the walked-to match is current");
    }
    let (nm, np) = stats(next);
    println!("search_next on-screen+fill {cols}x{rows}: median {nm:.3} ms, p95 {np:.3} ms");

    // The idle open field: nothing changed since the last fill, and the search is
    // still answering, so each fill redraws the highlights and nothing else.
    settled_search(&mut engine, &mut frame);
    assert!(has_current_match(&frame));
    let mut idle = Vec::new();
    for _ in 0..500 {
        let at = Instant::now();
        engine.fill(&mut frame);
        idle.push(at.elapsed().as_secs_f64() * 1e6);
        std::hint::black_box(&frame);
    }
    assert!(has_current_match(&frame), "idle fills keep the marks");
    assert!(
        frame
            .lines
            .last()
            .is_some_and(|line| line.text.contains("needle")),
        "idle fills keep the rows"
    );
    let (im, ip) = stats(idle);
    println!("idle-search fill {cols}x{rows} x500: median {im:.1} us, p95 {ip:.1} us");
    engine.kill();
}
