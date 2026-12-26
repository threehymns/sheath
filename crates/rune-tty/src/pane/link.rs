use super::Terminal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct LinkSpan {
    row: u16,
    first: u16,
    last: u16,
}

impl LinkSpan {
    fn covers(self, at: (u16, u16)) -> bool {
        at.1 == self.row && (self.first..=self.last).contains(&at.0)
    }
}

impl Terminal {
    /// Tracks the link under the pointer, or clears it when `at` is `None` (the pointer left the
    /// grid). Says whether the answer changed, which is the only thing the view has to know: a
    /// pointer moving across one link is a hit test and no frame.
    pub fn hover(&mut self, at: Option<(u16, u16)>, shift: bool) -> bool {
        if at == self.hover_cell {
            return false;
        }
        self.hover_cell = at;
        if !shift && let Some(at) = at {
            self.mouse(super::MouseAction::Hover, at, false);
        }
        if let Some(at) = at
            && self.hover_span.is_some_and(|span| span.covers(at))
        {
            return false;
        }
        #[cfg(has_engine)]
        let span = at.and_then(|at| {
            self.engine
                .as_ref()
                .and_then(|engine| engine.hyperlink_span(at))
                .map(|(first, last)| LinkSpan {
                    row: at.1,
                    first,
                    last,
                })
        });
        #[cfg(not(has_engine))]
        let span = {
            let _ = at;
            None
        };
        if span == self.hover_span {
            return false;
        }
        self.hover_span = span;
        true
    }

    /// The link under the pointer as `(row, first column, last column)`, for the underline the
    /// view draws over those cells.
    pub fn hovered(&self) -> Option<(u16, u16, u16)> {
        self.hover_span
            .map(|span| (span.row, span.first, span.last))
    }
}

#[cfg(all(test, has_engine))]
mod tests {
    use std::sync::Arc;

    use rune::Waker;

    use super::Terminal;
    use crate::engine::Engine;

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
