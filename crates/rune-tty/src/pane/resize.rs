//! How often a size-only resize may reflow the grid. A grip or divider move at display rate,
//! or a window edge dragged at display rate, used to reach the engine on every move or event: a
//! vty reflow, a PTY resize signal, a full readback and a full repaint per cell crossed, most
//! of them superseded before they were ever seen. While a size-only resize (a drag or a window
//! resize with unchanged cell metrics) is coalescing, the poll applies the latest grid size to
//! the engine at most once per [`RESIZE_COALESCE`] — the first size at once when the interval
//! has elapsed, then the latest size once the interval passes, and a window resize arms a wake
//! for that next application while a drag always applies its final size on the poll after it
//! ends. Between applications the last frame stands: the screen sizes its image from the frame,
//! so the pane shows the old grid inside its new rect until the next application. A font or
//! scale change is not size-only and still applies on the poll that sees it.

use std::time::{Duration, Instant};

/// How long a resize drag waits between applying sizes to the engine. Long enough that a
/// handful of moves a second reflow instead of a hundred, short enough that the grid keeps
/// up with a hand still moving: the drag paints the previous frame stretched in between.
pub(crate) const RESIZE_COALESCE: Duration = Duration::from_millis(100);

/// Whether a new grid size may be applied now: immediately for a font or scale change, and for
/// a size-only resize only once the interval since the last application has passed (or none has
/// happened yet, so the first size applies at once). The poll asks this while the engine is
/// borrowed from the pane, so it takes the throttle's state by value rather than the pane by
/// mutable reference.
#[cfg_attr(not(any(has_engine, test)), allow(dead_code))]
pub(super) fn resize_due(coalescing: bool, last: Option<Instant>, now: Instant) -> bool {
    !coalescing || last.is_none_or(|at| now.saturating_duration_since(at) >= RESIZE_COALESCE)
}

#[cfg(test)]
mod tests {
    use super::{RESIZE_COALESCE, resize_due};

    #[test]
    fn a_metric_resize_is_always_due() {
        let now = std::time::Instant::now();
        assert!(resize_due(false, Some(now), now));
        assert!(resize_due(false, None, now));
    }

    #[test]
    fn a_coalesced_resize_applies_first_then_once_per_interval() {
        let now = std::time::Instant::now();
        // No application yet: the first size goes through at once.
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

    /// A window resize is coalesced too: the first width change applies once the interval has
    /// passed, a rapid second change is deferred and arms a wake, and the wake applies the final
    /// width after resize events stop.
    #[cfg(has_engine)]
    #[test]
    fn window_resizes_coalesce_and_apply_the_final_size() {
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
        term.open(dir);
        for _ in 0..200 {
            let drew = term.drain(Some(&wake), theme).redraw;
            if !drew && !term.frame.lines.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(term.frame.cols, 48, "the laid-out grid is 48 columns");
        // Let the startup resize's interval pass so the first window resize is due at once.
        std::thread::sleep(RESIZE_COALESCE + std::time::Duration::from_millis(10));

        crate::layout_screen(&mut term, [0.0, 0.0, 800.0, 200.0]);
        term.drain(Some(&wake), theme);
        assert_eq!(term.frame.cols, 98, "the first window size applies at once");

        crate::layout_screen(&mut term, [0.0, 0.0, 1200.0, 200.0]);
        let drain = term.drain(Some(&wake), theme);
        assert_eq!(
            term.frame.cols, 98,
            "the next size is deferred inside the interval"
        );
        let wait = drain.resize.expect("a deferred window resize arms a wake");
        assert!(
            wait <= RESIZE_COALESCE,
            "the wake is inside the coalesce interval"
        );

        std::thread::sleep(wait + std::time::Duration::from_millis(10));
        let drain = term.drain(Some(&wake), theme);
        assert_eq!(term.frame.cols, 148, "the wake applies the final size");
        assert!(drain.resize.is_none(), "the applied size clears the wake");
        term.close();
    }
}
