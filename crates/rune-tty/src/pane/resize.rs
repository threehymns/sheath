//! How often a resize drag may reflow the grid, and the frame pieces the pane's scroll
//! shares with it. A grip or divider move at display rate used to reach the engine on every
//! move: a vty reflow, a PTY resize signal, a full readback and a full repaint per cell
//! crossed, most of them superseded before they were ever seen. While a resize drag is in
//! flight the poll therefore applies the size it lays out at to the engine at
//! most once per [`RESIZE_COALESCE`] — the first move of a drag at once, then the latest
//! size once the interval passes, and always the final size on the poll after the drag
//! ends. Between applications the last frame stands: the screen sizes its image from the
//! frame, so the pane shows the old grid inside its new rect until the next application.
//! A resize that is not a drag (a window resize, a font or scale change) is untouched and
//! applies on the poll that sees it.

use std::time::{Duration, Instant};

use super::Terminal;

/// How long a resize drag waits between applying sizes to the engine. Long enough that a
/// handful of moves a second reflow instead of a hundred, short enough that the grid keeps
/// up with a hand still moving: the drag paints the previous frame stretched in between.
pub(crate) const RESIZE_COALESCE: Duration = Duration::from_millis(100);

/// A row's place in the scroll: whole rows back from the bottom, and the fraction of a row the
/// content is shifted by. Keeping the fraction out of libghostty's viewport is what makes a
/// trackpad's small deltas move pixels without re-wrapping the screen.
pub fn split(scroll: f32) -> (usize, f32) {
    let scroll = scroll.max(0.0);
    let whole = scroll.floor();
    (whole as usize, scroll - whole)
}

/// Everything one frame's [`Terminal::drain`] produced. The app turns the copies into clipboard
/// writes and the notifications into toasts; the standalone window closes a block whose shell
/// ended. Copies and notifications are empty on the web build.
#[derive(Default)]
pub struct Drain {
    /// Whether the rows the view draws changed, so the frame is worth rebuilding.
    pub redraw: bool,
    /// Clipboard writes the shell asked for (OSC 52).
    pub copies: Vec<String>,
    /// Desktop notifications the shell sent (OSC 9, OSC 777).
    pub notifications: Vec<(String, String)>,
    /// Whether the shell behind the pane ended, so its caller can close it.
    pub exited: bool,
    /// How long until the cursor's next half, when it blinks.
    pub blink: Option<Duration>,
}

impl Drain {
    /// Folds another pane's poll into this one, keeping the soonest blink: a tab polls every
    /// block it holds and reports once.
    pub fn merge(&mut self, other: Drain) {
        self.redraw |= other.redraw;
        self.copies.extend(other.copies);
        self.notifications.extend(other.notifications);
        self.exited |= other.exited;
        self.blink = match (self.blink, other.blink) {
            (Some(soonest), Some(wait)) => Some(soonest.min(wait)),
            (soonest, wait) => soonest.or(wait),
        };
    }
}

#[cfg(has_engine)]
impl Terminal {
    /// Hands the desired grid size to the engine, or defers it while a resize drag is
    /// inside [`RESIZE_COALESCE`] of the last application. The desired size needs no
    /// storing: the poll recomputes it from the laid-out rect every frame, so what is
    /// applied when the interval passes — or the drag ends — is the latest one. Says
    /// whether the engine's size changed, as `Engine::resize` does.
    pub(super) fn resize_engine(
        &mut self,
        engine: &mut crate::engine::Engine,
        cols: u16,
        rows: u16,
    ) -> bool {
        let want = (cols, rows, self.cell, self.line, self.scale);
        if self.applied == Some(want) {
            return false;
        }
        if !resize_due(self.resizing, self.last_resize, Instant::now()) {
            return false;
        }
        let changed = engine.resize(cols, rows, (self.cell, self.line), self.scale);
        // The engine said no change only when its (clamped) size already is this one, so
        // recording the want is exact either way and spares the repeat call next poll.
        self.applied = Some(want);
        if changed {
            self.last_resize = Some(Instant::now());
        }
        changed
    }
}

/// Whether a new grid size may be applied now: always outside a resize drag, and inside
/// one only once the interval since the last application has passed (or none has happened
/// yet in this drag, so its first move applies at once).
#[cfg_attr(not(any(has_engine, test)), allow(dead_code))]
fn resize_due(resizing: bool, last: Option<Instant>, now: Instant) -> bool {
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
}
