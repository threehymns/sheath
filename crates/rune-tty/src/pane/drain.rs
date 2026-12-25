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
    /// How long until a deferred size-only resize applies, when window resizes are coalescing.
    pub resize: Option<Duration>,
}

impl Drain {
    /// Folds another pane's poll into this one, keeping the soonest blink: a tab polls every
    /// block it holds and reports once.
    pub fn merge(&mut self, other: Drain) {
        self.redraw |= other.redraw;
        self.copies.extend(other.copies);
        self.notifications.extend(other.notifications);
        self.exited |= other.exited;
        self.blink = soonest(self.blink, other.blink);
        self.resize = soonest(self.resize, other.resize);
    }
}

fn soonest(left: Option<Duration>, right: Option<Duration>) -> Option<Duration> {
    match (left, right) {
        (Some(soonest), Some(wait)) => Some(soonest.min(wait)),
        (soonest, wait) => soonest.or(wait),
    }
}
