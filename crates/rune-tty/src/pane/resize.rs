//! How often a resize may reflow the grid. A grip or divider move, an OS window drag, or a
//! scale change used to reach the engine on every event: a vty reflow, a PTY resize signal, a
//! full readback and a full repaint per cell crossed, most of them superseded before they were
//! ever seen. The poll therefore applies a new size to the engine at most once per
//! [`RESIZE_COALESCE`] — the first size of a stream at once, then the latest size once the
//! interval passes. A grip drag's first move and the size it lets go at apply at once (see
//! `begin_drag`/`end_drag` in layout.rs), and a size deferred when a window-resize stream goes
//! quiet applies on the poll the drain's resize wait wakes. Between applications the last frame
//! stands: the screen sizes its image from the frame, so the pane shows the old grid inside its
//! new rect until the next application.

use std::time::{Duration, Instant};

use super::Terminal;

/// How long a resize waits between applying sizes to the engine. Long enough that a handful of
/// moves a second reflow instead of a hundred, short enough that the grid keeps up with a hand
/// still moving: between applications the previous frame stands.
pub(crate) const RESIZE_COALESCE: Duration = Duration::from_millis(100);

/// Whether a new grid size may be applied now: at once when nothing has been applied yet (so a
/// stream's first size, and a drag's first move, go through) and once the interval since the
/// last application has passed. The poll asks this while the engine is borrowed from the pane,
/// so it takes the throttle's state by value rather than the pane by mutable reference.
#[cfg_attr(not(any(has_engine, test)), allow(dead_code))]
pub(super) fn resize_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.saturating_duration_since(at) >= RESIZE_COALESCE)
}

/// How long a size deferred at `now` still waits, or `None` when it may apply at `now`
/// (or nothing has been applied yet, so the next size needs no wait). The poll captures
/// this at its throttle check — with the same instant the check used — and carries it
/// out in `deferred_resize` for the drain to report; recomputing it later would read
/// `None` for a deferral whose interval ran out in between, losing the wake.
pub(super) fn resize_wait(last: Option<Instant>, now: Instant) -> Option<Duration> {
    let at = last?;
    let elapsed = now.saturating_duration_since(at);
    (elapsed < RESIZE_COALESCE).then(|| RESIZE_COALESCE - elapsed)
}

impl Terminal {
    /// How long until a size the poll deferred applies, when one is pending: the wait
    /// captured at the poll's throttle check, from that check's own instant. `None`
    /// when the last poll applied the size, held it already, or never reached the
    /// throttle. Captured rather than recomputed so a deferral made just inside the
    /// interval keeps its wake even when the interval runs out before the drain
    /// reads it — with a solid cursor nothing else would bring the poll back.
    pub(super) fn resize_wait(&self) -> Option<Duration> {
        self.deferred_resize
    }
}

#[cfg(test)]
mod tests {
    use super::{RESIZE_COALESCE, resize_due, resize_wait};

    #[test]
    fn a_resize_applies_first_then_once_per_interval() {
        let now = std::time::Instant::now();
        // No application yet: the first size of a stream goes through at once.
        assert!(resize_due(None, now));
        assert_eq!(resize_wait(None, now), None);
        // Inside the interval the next sizes wait...
        let soon = now + RESIZE_COALESCE / 2;
        assert!(!resize_due(Some(now), soon));
        assert_eq!(resize_wait(Some(now), soon), Some(RESIZE_COALESCE / 2));
        // ...and once it passes the latest size applies, with nothing left to wait for.
        // A wait recomputed at that point reads `None`, which is why the poll captures
        // its wait at the deferral instead of recomputing it in the drain (next test).
        let later = now + RESIZE_COALESCE;
        assert!(resize_due(Some(now), later));
        assert_eq!(resize_wait(Some(now), later), None);
    }

    /// The race the carried wait closes: a poll that defers a size 1 ms inside the
    /// interval captures the remaining wait at its throttle check, and the drain
    /// still reports that wait once the interval has run out. Recomputing it there
    /// reads `None` while the final size is unapplied, and with a solid cursor no
    /// caller would wake for it.
    #[test]
    fn a_deferral_captured_inside_the_interval_keeps_its_wait_past_the_deadline() {
        use crate::Terminal;

        let last = std::time::Instant::now();
        let deferred_at = last + RESIZE_COALESCE - std::time::Duration::from_millis(1);
        assert!(!resize_due(Some(last), deferred_at));
        let captured = resize_wait(Some(last), deferred_at);
        assert_eq!(captured, Some(std::time::Duration::from_millis(1)));

        // The poll carries the capture out; past the deadline a recomputation finds
        // no wait, but the carried one is still reported to the caller.
        let mut term = Terminal::new();
        term.last_resize = Some(last);
        term.deferred_resize = captured;
        std::thread::sleep(RESIZE_COALESCE + std::time::Duration::from_millis(50));
        assert_eq!(
            resize_wait(Some(last), std::time::Instant::now()),
            None,
            "a recomputation past the deadline reads no wait (the old bug)"
        );
        assert_eq!(
            term.resize_wait(),
            Some(std::time::Duration::from_millis(1)),
            "the wait captured at the deferral survives the deadline"
        );
    }

    /// The poll path end to end: a drag's first size applies, the next is deferred inside
    /// the interval, and ending the drag applies the final size on the next poll.
    #[cfg(has_engine)]
    #[test]
    fn a_drag_coalesces_resizes_until_it_ends() {
        use std::sync::Arc;

        use rune::Waker;

        use crate::Terminal;

        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.cell = 8.0;
        term.line = 16.0;
        crate::layout_screen(&mut term, [0.0, 0.0, 400.0, 200.0]);
        term.open(dir.clone());
        for _ in 0..200 {
            let drew = term.drain(Some(&wake), theme).redraw;
            if !drew && !term.frame.lines.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(term.frame.cols, 48, "the laid-out grid is 48 columns");

        term.begin_drag();
        crate::layout_screen(&mut term, [0.0, 0.0, 800.0, 200.0]);
        term.drain(Some(&wake), theme);
        assert_eq!(term.frame.cols, 98, "the drag's first size applies at once");

        crate::layout_screen(&mut term, [0.0, 0.0, 1200.0, 200.0]);
        term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 98,
            "the next size is deferred inside the interval"
        );

        term.end_drag();
        term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 148,
            "ending the drag applies the final size"
        );
        term.close();
    }

    /// The same poll path with no drag at all, as an OS window resize drives it: the first
    /// size applies, the next inside the interval is deferred (and the drain says how long
    /// until it may apply, so the caller wakes for it), and the final size lands on the poll
    /// after the interval once the stream has settled.
    #[cfg(has_engine)]
    #[test]
    fn a_window_resize_stream_coalesces_and_lands_its_final_size() {
        use std::sync::Arc;

        use rune::Waker;

        use crate::Terminal;

        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.cell = 8.0;
        term.line = 16.0;
        crate::layout_screen(&mut term, [0.0, 0.0, 400.0, 200.0]);
        term.open(dir.clone());
        for _ in 0..200 {
            let drew = term.drain(Some(&wake), theme).redraw;
            if !drew && !term.frame.lines.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(term.frame.cols, 48, "the laid-out grid is 48 columns");

        crate::layout_screen(&mut term, [0.0, 0.0, 800.0, 200.0]);
        term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 98,
            "the stream's first size applies at once"
        );

        crate::layout_screen(&mut term, [0.0, 0.0, 1200.0, 200.0]);
        let drain = term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 98,
            "the next size is deferred inside the interval"
        );
        let wait = drain.resize.expect("the deferred size reports its wait");
        assert!(
            wait <= RESIZE_COALESCE,
            "the wait is what is left of the interval, not a full one: {wait:?}"
        );

        std::thread::sleep(RESIZE_COALESCE + std::time::Duration::from_millis(50));
        term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 148,
            "the final size lands once the interval passes"
        );
        assert_eq!(
            term.drain(Some(&wake), theme).resize,
            None,
            "and nothing is left pending"
        );
        term.close();
    }
}
