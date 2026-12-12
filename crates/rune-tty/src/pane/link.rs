//! The link the pointer is over (OSC 8), which the pane underlines the way Ghostty shows one.
//! What a link covers on its row is the engine's answer, not the pane's: this only remembers
//! which span the pointer was last over, so a pointer moving within one link draws nothing.

use super::Terminal;

#[cfg_attr(not(has_engine), allow(dead_code))]
impl Terminal {
    /// Tracks the link under the pointer, or clears it when `at` is `None` (the pointer left the
    /// grid). Says whether the answer changed, which is the only thing the view has to know: a
    /// pointer moving across one link is a hit test and no frame.
    pub fn hover(&mut self, at: Option<(u16, u16)>, shift: bool) -> bool {
        // Moving inside one cell is the common case, dozens of times a second: answering it from
        // the last cell is what keeps a pointer crossing the grid from hitting the terminal at
        // all. Only a move to another cell scans the row.
        if at == self.hover_cell {
            return false;
        }
        self.hover_cell = at;
        // The same cell a frame was drawn for is also the unit a program sees motion in: a
        // program tracking every motion (mode 1003) gets one move per cell crossed, which is
        // what its hover highlight and its own pointer cursor are drawn from. Shift keeps the
        // mouse for the pane, as it does for a drag.
        if !shift && let Some(at) = at {
            self.mouse(super::MouseAction::Hover, at, false);
        }
        // Inside the span already underlined, the answer is known: re-walking the row to
        // relearn it cost a span walk per cell crossed, quadratic in the link's length,
        // and the underline only changes once the pointer leaves the span. A program that
        // redraws the link under a pointer moving within the old span is seen late, the
        // same staleness as the same-cell answer above.
        if let Some(at) = at
            && let Some((row, start, end)) = self.hover
            && at.1 == row
            && (start..=end).contains(&at.0)
        {
            return false;
        }
        #[cfg(has_engine)]
        let span = at.and_then(|at| {
            self.engine
                .as_ref()
                .and_then(|engine| engine.hyperlink_span(at))
                .map(|(start, end)| (at.1, start, end))
        });
        #[cfg(not(has_engine))]
        let span = {
            let _ = at;
            None
        };
        if span == self.hover {
            return false;
        }
        self.hover = span;
        true
    }

    /// The link under the pointer as `(row, first column, last column)`, for the underline the
    /// view draws over those cells.
    pub fn hovered(&self) -> Option<(u16, u16, u16)> {
        self.hover
    }
}

#[cfg(all(test, has_engine))]
mod tests {
    use std::sync::Arc;

    use rune::Waker;

    use super::Terminal;
    use crate::engine::Engine;

    /// A pane holding a spawned engine fed straight in the parser, so the screen is exactly
    /// what the test feeds and not whatever the shell's prompt prints, as in the layout
    /// tests' seeded pane.
    fn seeded() -> Terminal {
        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let engine = Engine::spawn(&dir, 40, 10, (8.0, 16.0), 2.0, crate::theme(true), wake)
            .expect("a shell on a pty");
        let mut term = Terminal::new();
        term.open(dir);
        term.engine = Some(engine);
        term
    }

    /// Moving inside the underlined span answers from the cache: even after the program
    /// redraws a shorter link under the pointer, the stale answer stands until the pointer
    /// leaves the span, and only then does the row rescan.
    #[test]
    fn a_hover_stays_put_inside_its_span_and_rescans_once_outside() {
        let mut term = seeded();
        let feed = |term: &mut Terminal, bytes: &[u8]| {
            term.engine.as_mut().expect("the seeded shell").feed(bytes);
        };
        feed(
            &mut term,
            b"\x1b[2J\x1b[H\x1b]8;;https://example.com\x1b\\example\x1b]8;;\x1b\\",
        );
        // Shift keeps the mouse for the pane, so nothing here reaches the program.
        assert!(
            term.hover(Some((0, 0)), true),
            "entering the link underlines it"
        );
        assert_eq!(term.hovered(), Some((0, 0, 6)));
        assert!(
            !term.hover(Some((3, 0)), true),
            "moving within the span changes nothing"
        );
        assert_eq!(term.hovered(), Some((0, 0, 6)));

        // The program redraws a shorter link over the same text: a rescan at (3, 0) would
        // now find no link, so keeping the old span proves the cache answered.
        feed(
            &mut term,
            b"\x1b[2J\x1b[H\x1b]8;;https://short.example\x1b\\exa\x1b]8;;\x1b\\mple",
        );
        assert!(
            !term.hover(Some((4, 0)), true),
            "inside the old span the redrawn link is seen late"
        );
        assert_eq!(
            term.hovered(),
            Some((0, 0, 6)),
            "the stale span stands while the pointer is inside it"
        );

        assert!(
            term.hover(Some((8, 0)), true),
            "leaving the span rescans, and the plain cell clears it"
        );
        assert_eq!(term.hovered(), None);
        assert!(
            term.hover(Some((1, 0)), true),
            "re-entering the redrawn link rescans and finds its shorter span"
        );
        assert_eq!(term.hovered(), Some((0, 0, 2)));
        assert!(
            !term.hover(Some((2, 0)), true),
            "and moving within that span is answered from the cache again"
        );
        assert_eq!(term.hovered(), Some((0, 0, 2)));
    }
}
