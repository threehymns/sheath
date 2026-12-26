use std::time::{Duration, Instant};

pub(crate) const RESIZE_COALESCE: Duration = Duration::from_millis(100);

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
        assert!(resize_due(true, None, now));
        let soon = now + RESIZE_COALESCE / 2;
        assert!(!resize_due(true, Some(now), soon));
        let later = now + RESIZE_COALESCE;
        assert!(resize_due(true, Some(now), later));
    }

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
