//! How often a resize drag may reflow the grid. A grip or divider move at display rate
//! used to reach the engine on every move: a vty reflow, a PTY resize signal, a full
//! readback and a full repaint per cell crossed, most of them superseded before they
//! were ever seen. While a resize drag is in
//! flight the poll therefore applies the size it lays out at to the engine at
//! most once per [`RESIZE_COALESCE`] — the first move of a drag at once, then the latest
//! size once the interval passes, and always the final size on the poll after the drag
//! ends. Between applications the last frame stands: the screen sizes its image from the
//! frame, so the pane shows the old grid inside its new rect until the next application.
//! A resize that is not a drag (a window resize, a font or scale change) is untouched and
//! applies on the poll that sees it.

use std::time::{Duration, Instant};

/// How long a resize drag waits between applying sizes to the engine. Long enough that a
/// handful of moves a second reflow instead of a hundred, short enough that the grid keeps
/// up with a hand still moving: the drag paints the previous frame stretched in between.
pub(crate) const RESIZE_COALESCE: Duration = Duration::from_millis(100);

/// Whether a new grid size may be applied now: always outside a resize drag, and inside
/// one only once the interval since the last application has passed (or none has happened
/// yet in this drag, so its first move applies at once). The poll asks this while the
/// engine is borrowed from the pane, so it takes the throttle's state by value rather
/// than the pane by mutable reference.
#[cfg_attr(not(any(has_engine, test)), allow(dead_code))]
pub(super) fn resize_due(resizing: bool, last: Option<Instant>, now: Instant) -> bool {
    !resizing || last.is_none_or(|at| now.saturating_duration_since(at) >= RESIZE_COALESCE)
}

#[cfg(test)]
mod tests {
    use super::{RESIZE_COALESCE, resize_due};

    #[test]
    fn a_non_drag_resize_is_always_due() {
        let now = std::time::Instant::now();
        assert!(resize_due(false, Some(now), now));
        assert!(resize_due(false, None, now));
    }

    #[test]
    fn a_drag_applies_first_then_once_per_interval() {
        let now = std::time::Instant::now();
        // No application in this drag yet: the first size goes through at once.
        assert!(resize_due(true, None, now));
        // Inside the interval the next sizes wait...
        let soon = now + RESIZE_COALESCE / 2;
        assert!(!resize_due(true, Some(now), soon));
        // ...and once it passes the latest size applies.
        let later = now + RESIZE_COALESCE;
        assert!(resize_due(true, Some(now), later));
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

    /// A shell opened before any layout waits instead of spawning at the clamped
    /// 2x1 grid the `[0; 4]` default rect would give it: the poll before layout
    /// starts nothing, and the polls after it start the shell at the real size.
    #[cfg(has_engine)]
    #[test]
    fn a_shell_waits_for_layout_instead_of_spawning_at_the_clamped_size() {
        use std::sync::Arc;

        use rune::Waker;

        use crate::Terminal;

        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.cell = 8.0;
        term.line = 16.0;
        term.open(dir.clone());
        term.drain(Some(&wake), theme);
        assert!(!term.has_session(), "no layout yet, so no shell");
        assert!(term.awaiting_spawn(), "and the spawn is still waiting");

        crate::layout_screen(&mut term, [0.0, 0.0, 400.0, 200.0]);
        for _ in 0..200 {
            let drew = term.drain(Some(&wake), theme).redraw;
            if !drew && !term.frame.lines.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            (term.frame.cols, term.frame.rows),
            (48, 12),
            "the shell started at the laid-out grid, with no resize on the way"
        );
        assert!(!term.awaiting_spawn(), "and nothing is waiting any more");
        term.close();
    }
}
