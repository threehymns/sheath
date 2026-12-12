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
