//! Whether the pane shows, how tall it is, and what a drag through its minimum does. The grid,
//! the shell and the frame live beside this module; nothing here touches any of them.

use std::path::PathBuf;

use super::{COLLAPSE_DRAG, MAX_HEIGHT, MIN_HEIGHT, Terminal};
use crate::grid::Frame;

// The pane's state is built on both targets; only the native build has an engine behind it, so
// the web build's copy has fields and methods nothing reads.
#[cfg_attr(not(has_engine), allow(dead_code))]
impl Terminal {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn set_height(&mut self, height: f32) {
        if height.is_finite() {
            self.height = height.round().clamp(MIN_HEIGHT, MAX_HEIGHT);
        }
    }

    /// Hides the pane and leaves the shell running, so collapsing and opening it again is the
    /// same session. [`close`](Terminal::close) is what ends the shell.
    pub fn collapse(&mut self) {
        self.open = false;
        self.set_focus(false);
        self.pending = None;
        self.clear_selection();
    }

    /// Hides the pane and ends its shell, so opening it again starts a fresh session in the
    /// folder on screen.
    pub fn close(&mut self) {
        // The engine leaves before the collapse, so losing focus does not write a report into a
        // PTY that is about to be hung up.
        #[cfg(has_engine)]
        let engine = self.engine.take();
        self.collapse();
        #[cfg(has_engine)]
        if let Some(mut engine) = engine {
            engine.kill();
        }
        self.frame = Frame::default();
        self.scroll = 0.0;
        self.fresh = true;
        self.copies.clear();
        self.search = None;
    }

    /// Whether the shell behind the pane has exited, which closes the pane: a dead shell has no
    /// prompt to type at, and opening the pane again starts a fresh one.
    pub fn shell_exited(&self) -> bool {
        #[cfg(has_engine)]
        if let Some(engine) = &self.engine {
            return engine.shell_exited();
        }
        false
    }

    /// Shows the pane in `dir`, starting a shell there the first time and keeping the one it
    /// already has — brought to `dir` first when it is somewhere else: "Open Terminal Here"
    /// means here, and a shell resurfaced in the folder it started in is a pane that ignored
    /// the command it was just given.
    pub fn open(&mut self, dir: PathBuf) {
        self.open_inner(dir, true);
    }

    /// Shows the pane in `dir`, starting a shell there the first time and keeping the one it
    /// already has — brought to `dir` first when it is somewhere else: "Open Terminal Here"
    /// means here, and a shell resurfaced in the folder it started in is a pane that ignored
    /// the command it was just given. `follow` is for the explicit opens (the row menu, the
    /// command bar, the toggle): bringing the pane back with a drag must not type a `cd` into
    /// whatever program happens to be running.
    fn open_inner(&mut self, dir: PathBuf, follow: bool) {
        #[cfg(not(has_engine))]
        let _ = follow;
        if !self.open {
            self.open = true;
            self.fresh = true;
            #[cfg(has_engine)]
            if self.engine.is_none() {
                self.pending = Some(dir.clone());
            }
            #[cfg(not(has_engine))]
            {
                let _ = dir;
                // The reason differs by build: a browser tab has no shell at all, and a
                // native build without the terminal feature was made without one on purpose.
                #[cfg(target_arch = "wasm32")]
                let why = "the browser tab has no shell";
                #[cfg(not(target_arch = "wasm32"))]
                let why = "this build was made without the terminal (rebuild with \
                    `--features terminal`)";
                self.notice = Some(format!("No terminal here: {why}."));
            }
        }
        #[cfg(has_engine)]
        if follow {
            self.follow_to(&dir);
        }
        self.set_focus(true);
    }

    /// Types a `cd` into the running shell when it reports (OSC 7) a folder other than `dir`.
    /// A program holding the mouse has the terminal's input, so nothing is typed at it; a
    /// shell that never reported its folder is left where it is rather than guessed at.
    #[cfg(has_engine)]
    fn follow_to(&mut self, dir: &std::path::Path) {
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        if engine.mouse_tracking() {
            return;
        }
        let Some(pwd) = engine.pwd() else {
            return;
        };
        if pwd == dir {
            return;
        }
        #[cfg(windows)]
        let command = format!("cd {}\n", shell_quote_windows(&dir.display().to_string()));
        #[cfg(not(windows))]
        let command = format!("cd -- {}\n", shell_quote(&dir.display().to_string()));
        engine.write(command.as_bytes());
        self.scroll_to_bottom();
    }

    pub fn toggle(&mut self, dir: PathBuf) {
        if self.open {
            self.collapse();
        } else {
            self.open(dir);
        }
    }

    /// Shows the pane at `height`, for a drag up from the bottom edge: a collapsed pane brings
    /// its shell back, a closed one starts a fresh shell in `dir`, and neither takes the
    /// keyboard from the browser.
    pub fn expand(&mut self, dir: PathBuf, height: f32) {
        // A drag brings the pane back as it was: no following to `dir`, which here is only
        // the folder the browser is in, not a folder the user asked the shell to go to.
        self.open_inner(dir, false);
        self.opened = true;
        self.set_focus(false);
        self.set_height(height);
    }

    /// Starts a drag gesture: nothing has been shown yet, so releasing it while the pane is
    /// collapsed is a click. A drag that opens the pane marks itself with [`did_open`].
    pub fn begin_drag(&mut self) {
        self.opened = false;
    }

    /// Whether the drag in flight has shown the pane at least once.
    pub fn did_open(&self) -> bool {
        self.opened
    }

    /// Applies a drag's target height while the pointer moves. An open pane resizes to it and
    /// collapses once it is pushed well past the minimum; a collapsed one opens when the drag
    /// reaches the minimum. The gap between those two points is a dead band: a drag sitting in
    /// it keeps whatever the pane was, so the handle cannot flip the pane in and out as the
    /// pointer moves a point at a time.
    pub fn drag(&mut self, wanted: f32, dir: PathBuf) {
        if self.open {
            if wanted < MIN_HEIGHT - COLLAPSE_DRAG {
                self.collapse();
            } else {
                self.set_height(wanted);
            }
        } else if wanted >= MIN_HEIGHT {
            self.expand(dir, wanted);
        }
    }
}

/// A path quoted for PowerShell (the shell a Windows pane starts, `cmd.exe` only as a last
/// fallback): plain paths stay plain, anything else is single-quoted with embedded quotes
/// doubled, which is PowerShell's escape.
#[cfg(all(windows, has_engine))]
fn shell_quote_windows(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@'
                        | b'%'
                        | b'+'
                        | b'='
                        | b':'
                        | b','
                        | b'.'
                        | b'/'
                        | b'-'
                        | b'~'
                        | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for a POSIX shell, as `App` quotes the paths a drop types (the pane crate
/// cannot reach the app's copy): plain paths stay plain, anything else is single-quoted with
/// embedded quotes escaped the POSIX way.
#[cfg(has_engine)]
fn shell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_owned();
    }
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}
