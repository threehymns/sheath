use crate::app::App;
use rune::{Tx, WakeKey};

/// The blink timer's replaceable wake token (see `scrolling.rs` for the poll's other
/// keys): re-asking each poll replaces the one pending entry.
const BLINK_WAKE: WakeKey = WakeKey::new(5);
/// The deferred window-resize wake token: re-asking each poll replaces the one pending entry.
const RESIZE_WAKE: WakeKey = WakeKey::new(7);

impl App {
    /// Shows the pane, or collapses it. Opening starts a shell in the folder on screen the first
    /// time; after that the shell keeps its session, so collapsing and opening again is the same
    /// session.
    pub fn toggle_terminal(&mut self) {
        // `perform` reaches this from its chord without asking `action_enabled`, so the toggle
        // carries the same guard the palette applies: no shell inside an archive, and none
        // where the folder on screen is not a directory to start one in. The explicit opens
        // (`open_terminal_here`, `open_terminal_in_selection`) are not toggles and keep their
        // own menu predicates.
        if self.in_archive() || !crate::vfs::is_dir(&self.cwd) {
            return;
        }
        self.term.toggle(self.cwd.clone());
    }

    /// Opens the pane in `dir` for an explicit "open here": a shell already showing there is
    /// taken to `dir` at its empty prompt when it safely can be, and replaced by a fresh
    /// shell in `dir` when it cannot (busy, half-typed, unmarked prompt, unknown quoting).
    /// A first open is unchanged: it starts a shell in `dir` either way.
    pub(super) fn open_terminal_at(&mut self, dir: std::path::PathBuf) {
        self.term.open_here(dir);
    }

    pub fn terminal_copy(&mut self, tx: &mut Tx) {
        if let Some(text) = self.term.copy_selection()
            && !text.trim().is_empty()
        {
            tx.copy(text);
        }
    }

    /// Pastes the system clipboard's text into the shell, read on Rune's clipboard worker:
    /// a synchronous read here stopped the event thread on the OS round-trip. A browser tab
    /// has no shell to paste into, and its clipboard asks the browser instead.
    pub fn terminal_paste(&mut self, tx: &mut Tx) {
        // The read lands in a later frame, and the shell behind it may end and be replaced
        // meanwhile: bound the result to the session it was read for.
        let session = self.term.session_generation();
        tx.read_clipboard(move |s: &mut App, content, _| {
            let text = content.text();
            if !text.is_empty() {
                s.term.paste_for_session(text, session);
            }
        });
    }

    /// Asks for the frame a pane change needs when the shell will not ask for one. A key can
    /// move rows the shell knows nothing about — Escape dismissing a selection, a select-all
    /// widening it — and the frame's poll has already run by the time the key is routed, so
    /// without this the rows wait for whatever draws next.
    pub fn terminal_frame(&self, tx: &mut Tx) {
        if self.term.frame_stale() {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }

    /// Drains the PTY and rebuilds the frame when it changed. Runs in the frame's poll, so the
    /// waker the reader thread holds only has to ask for the next frame.
    pub(super) fn poll_terminal(&mut self, tx: &mut Tx) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = tx;
            false
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dark = self.dark.get();
            let theme = rune_tty::theme(dark);
            // The grid is sized in the font's own cell, so the shell is told the columns and rows
            // the rows are actually drawn at.
            self.term
                .measure(rune_theme_opencode::kit(dark).ty.mono, self.scale.get());
            let drain = self.term.drain(self.wake.as_ref(), theme);
            for text in drain.copies {
                tx.copy(text);
            }
            for (title, body) in drain.notifications {
                self.raise_terminal_notice(title, body);
            }
            // A shell that exited closes its pane, the way Ghostty closes when its command ends:
            // there is no prompt left to type at, and the next open starts a fresh shell. The
            // clipboard and notifications above are drained first, so a program that copied
            // something on its way out still reaches the app.
            let mut redraw = drain.redraw;
            if drain.exited {
                self.term.close();
                redraw = true;
            }
            // A blinking cursor asks for the frame that shows its next half, and nothing else:
            // a solid cursor leaves the loop idle.
            if let Some(wait) = drain.blink {
                tx.wake_after_key(BLINK_WAKE, wait);
            } else {
                tx.cancel_wake(BLINK_WAKE);
            }
            if let Some(wait) = drain.resize {
                tx.wake_after_key(RESIZE_WAKE, wait);
            } else {
                tx.cancel_wake(RESIZE_WAKE);
            }
            redraw
        }
    }

    /// A notification the shell sent with OSC 9 or OSC 777 becomes a toast, which is the app's
    /// one place for what a program wants to say.
    fn raise_terminal_notice(&mut self, title: String, body: String) {
        let title = if title.trim().is_empty() {
            "Terminal".to_owned()
        } else {
            title
        };
        let detail = if body.trim().is_empty() {
            "The shell sent a notification.".to_owned()
        } else {
            body
        };
        let report = format!("{title}\n{detail}");
        let notice = crate::notice::Notice::new("terminal", title, detail, report);
        // One toast per shell: a program that notifies repeatedly replaces its own, instead of
        // stacking a column of them, because the stack coalesces copies by key.
        self.show_notice(notice);
    }

    pub fn remember_terminal_height(&mut self) {
        let height = self.term.height();
        self.save_session(|session| session.remember_pane(height));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyed wake replaces, and a cancel removes, the deadline stored under its key. The
    /// blink key must not share a key with the poll's other timers, or the terminal's cancel
    /// would drop another timer's wake and that timer's ask would replace the cursor blink.
    #[test]
    fn the_blink_wake_shares_no_key_with_the_polls_other_timers() {
        for (name, key) in [
            ("drives", super::super::scrolling::DRIVES_WAKE),
            ("watch", super::super::scrolling::WATCH_WAKE),
            ("toast", super::super::scrolling::TOAST_WAKE),
            ("drag edge", super::super::scrolling::DRAG_EDGE_WAKE),
            ("session settle", super::super::scrolling::SETTLE_WAKE),
            ("resize", super::RESIZE_WAKE),
        ] {
            assert!(BLINK_WAKE != key, "the blink wake shares the {name} key");
        }
        assert!(
            RESIZE_WAKE != BLINK_WAKE,
            "the resize wake shares the blink key"
        );
    }
}
