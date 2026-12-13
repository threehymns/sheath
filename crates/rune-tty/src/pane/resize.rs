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

/// How long a deferred size still waits, or `None` when it may apply now (or nothing has been
/// applied yet, so the next size needs no wait). The drain carries this to the caller, whose
/// wake brings the poll back for the final size after a resize stream settles.
pub(super) fn resize_wait(last: Option<Instant>, now: Instant) -> Option<Duration> {
    let at = last?;
    let elapsed = now.saturating_duration_since(at);
    (elapsed < RESIZE_COALESCE).then(|| RESIZE_COALESCE - elapsed)
}

impl Terminal {
    /// The size a poll would apply now: the grid the rect fits, with the cell metrics and scale
    /// it was measured at.
    pub(super) fn want(&self) -> (u16, u16, f32, f32, f32) {
        let (cols, rows) = self.grid_size();
        (cols, rows, self.cell, self.line, self.scale)
    }

    /// How long until a size the poll deferred applies, when one is pending: the recomputed
    /// want still differs from what the engine holds, and the interval has not run out. `None`
    /// when the engine already holds the want, or the interval has passed and the next poll
    /// applies it without being woken for it.
    pub(super) fn resize_wait(&self) -> Option<Duration> {
        (self.applied != Some(self.want()))
            .then(|| resize_wait(self.last_resize, Instant::now()))
            .flatten()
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
        let later = now + RESIZE_COALESCE;
        assert!(resize_due(Some(now), later));
        assert_eq!(resize_wait(Some(now), later), None);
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
