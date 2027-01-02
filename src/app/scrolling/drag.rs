//! Edge scrolling for a file drag or marquee held at the list's edge.

use super::{DRAG_EDGE_WAKE, FILES};
use crate::app::App;
use rune::{DragAutoScroll, Tx};

impl App {
    /// Scrolls the list at the edge while a file drag or marquee holds the pointer there.
    /// Rune's pointer-drag mode would also scroll for column and terminal grips dragged over
    /// the list, so the two list gestures use Rune's auto-scroll speed curve directly on the
    /// native viewport's instant scroll request instead.
    pub(super) fn drag_edge_scroll(&mut self, t: f64, tx: &mut Tx) -> bool {
        let pointer = match (&self.file_drag, &self.marquee) {
            (Some(drag), _) if drag.dragging => Some(drag.pointer),
            (_, Some(marquee)) if marquee.dragging => Some(marquee.current),
            _ => None,
        };
        let Some((x, y)) = pointer else {
            self.drag_scroll_clock = None;
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        };
        let dt = self
            .drag_scroll_clock
            .replace(t)
            .map_or(0.0, |last| (t - last).clamp(0.0, 0.05));
        let rect = self.rows_view;
        let speed = if rect[3] > 0.0 && x >= rect[0] && x <= rect[0] + rect[2] {
            DragAutoScroll::default().speed(y, rect[1], rect[1] + rect[3])
        } else {
            0.0
        };
        if speed == 0.0 {
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        }
        if dt <= 0.0 {
            tx.wake_after_key(DRAG_EDGE_WAKE, std::time::Duration::from_millis(16));
            return false;
        }
        let pos = self.files_scroll_at.get();
        let offset = f64::from(pos.offset[1].max(0.0));
        let max = f64::from(pos.max[1].max(0.0));
        let next = (offset + f64::from(speed) * dt).clamp(0.0, max);
        if (next - offset).abs() <= f64::EPSILON {
            tx.cancel_wake(DRAG_EDGE_WAKE);
            return false;
        }
        tx.scroll_to_y_f64(FILES, next);
        tx.wake_after_key(DRAG_EDGE_WAKE, std::time::Duration::from_millis(16));
        true
    }
}
