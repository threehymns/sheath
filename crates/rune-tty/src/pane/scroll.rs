//! The pane's scroll: where the rows sit in the scrollback, whole rows back from the bottom
//! plus the fraction of a row the content is shifted by. Keeping the fraction out of
//! libghostty's viewport is what makes a trackpad's small deltas move pixels without
//! re-wrapping the screen.

use super::Terminal;

/// A row's place in the scroll: whole rows back from the bottom, and the fraction of a row the
/// content is shifted by. Keeping the fraction out of libghostty's viewport is what makes a
/// trackpad's small deltas move pixels without re-wrapping the screen.
pub fn split(scroll: f32) -> (usize, f32) {
    let scroll = scroll.max(0.0);
    let whole = scroll.floor();
    (whole as usize, scroll - whole)
}

// The pane's state is built on both targets; only the native build has an engine behind it, so
// the web build's copy has fields and methods nothing reads.
#[cfg_attr(not(has_engine), allow(dead_code))]
impl Terminal {
    /// The wheel's delta in points: a whole line per twenty points, kept fractional so a
    /// trackpad glides and a notched wheel still lands on a line.
    pub fn wheel(&mut self, dy: f32) -> bool {
        if !self.open {
            return false;
        }
        let lines = dy / self.line;
        if lines == 0.0 {
            return false;
        }
        self.scroll = (self.scroll + lines).max(0.0);
        self.clamp_scroll();
        self.sync_scroll();
        self.refresh();
        true
    }

    pub fn scroll_to_bottom(&mut self) {
        if self.scroll == 0.0 {
            return;
        }
        self.scroll = 0.0;
        self.sync_scroll();
        self.refresh();
    }

    /// How far the content is shifted down, in points.
    pub fn offset(&self) -> f32 {
        split(self.scroll).1 * self.line
    }

    pub fn scroll_back(&self) -> usize {
        split(self.scroll).0
    }

    pub(super) fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        if self.scroll > max {
            self.scroll = max;
            self.sync_scroll();
        }
    }

    fn max_scroll(&self) -> f32 {
        #[cfg(has_engine)]
        if let Some(engine) = &self.engine {
            return engine.scrollback() as f32;
        }
        0.0
    }

    fn sync_scroll(&mut self) {
        let (rows, _) = split(self.scroll);
        #[cfg(has_engine)]
        if let Some(engine) = self.engine.as_mut()
            && engine.set_scroll(rows)
        {
            self.fresh = true;
        }
        #[cfg(not(has_engine))]
        let _ = rows;
    }

    /// Sets the scroll without a shell, so a test can check where a fractional offset draws.
    #[cfg(feature = "text-renderer")]
    pub fn scroll_for_test(&mut self, scroll: f32) {
        self.scroll = scroll.max(0.0);
    }
}
