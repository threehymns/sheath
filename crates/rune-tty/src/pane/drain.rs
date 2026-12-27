//! Everything one frame's [`Terminal::drain`](super::Terminal::drain) produced. The app turns the
//! copies into clipboard writes and the notifications into toasts; the standalone window closes a
//! block whose shell ended. Copies and notifications are empty on the web build.

use std::time::Duration;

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
    /// How long until a resize the poll deferred may apply to the engine (see `resize.rs`):
    /// the caller wakes for it, so the final size of a resize stream that went quiet still
    /// lands instead of waiting for a frame nobody asked for.
    pub resize: Option<Duration>,
}

impl Drain {
    /// Folds another pane's poll into this one, keeping the soonest of each wait: a tab polls
    /// every block it holds and reports once.
    pub fn merge(&mut self, other: Drain) {
        self.redraw |= other.redraw;
        self.copies.extend(other.copies);
        self.notifications.extend(other.notifications);
        self.exited |= other.exited;
        self.blink = soonest(self.blink, other.blink);
        self.resize = soonest(self.resize, other.resize);
    }

    /// The soonest deadline the caller must wake for: the next blink half, or a deferred
    /// resize becoming due, whichever comes first. `None` when neither is pending, so an
    /// idle pane never asks for a frame.
    pub fn wait(&self) -> Option<Duration> {
        soonest(self.blink, self.resize)
    }
}

/// The earlier of two deadlines, either of which may already have passed: an absent one never
/// wins over a present one.
fn soonest(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    }
}
