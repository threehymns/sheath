//! Whether the pane shows, how tall it is, and what a drag through its minimum does. The grid,
//! the shell and the frame live beside this module; nothing here touches any of them.

use std::path::PathBuf;

use super::{COLLAPSE_DRAG, MAX_HEIGHT, MIN_HEIGHT, Terminal};
#[cfg(has_engine)]
use crate::engine::ShellKind;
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
        self.session = self.session.wrapping_add(1);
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

    /// Whether the shell behind the pane is sitting at an empty prompt, so typing at it
    /// cannot land in a running program or extend a half-typed command.
    pub fn shell_input_ready(&mut self) -> bool {
        #[cfg(has_engine)]
        if let Some(engine) = self.engine.as_mut() {
            return engine.shell_input_ready();
        }
        false
    }

    /// Whether an open pane has a shell behind it that can take input (paths dropped on it
    /// are typed at the prompt): no engine, nothing to type into.
    pub fn accepts_input(&self) -> bool {
        #[cfg(has_engine)]
        {
            self.open && self.engine.is_some()
        }
        #[cfg(not(has_engine))]
        {
            false
        }
    }

    /// Types the shell's own navigation command into the running shell when it reports
    /// (OSC 7) a folder other than `dir`, but only at an empty prompt: a program with the
    /// terminal's input (mouse tracking or not) would swallow the command as its own
    /// input, and a half-typed line would be submitted by the command's newline. A shell
    /// whose readiness cannot be shown is left where it is rather than guessed at.
    #[cfg(has_engine)]
    fn follow_to(&mut self, dir: &std::path::Path) {
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        if !engine.shell_input_ready() {
            return;
        }
        let Some(pwd) = engine.pwd() else {
            return;
        };
        if pwd == dir {
            return;
        }
        let command = navigation_bytes(engine.shell_kind(), dir);
        engine.write(&command);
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

/// The command that takes `kind`'s shell to `path`, in that shell's own form: PowerShell
/// gets `-LiteralPath` so wildcard characters in folder names stay literal, and `cmd`
/// gets `/d` so the change also switches drives.
#[cfg(has_engine)]
fn navigation_command(kind: ShellKind, path: &str) -> String {
    match kind {
        ShellKind::PowerShell => {
            format!("Set-Location -LiteralPath {}\n", shell_quote_windows(path))
        }
        ShellKind::Cmd => format!("cd /d {}\n", shell_quote_cmd(path)),
        ShellKind::Elvish => format!("cd {}\n", shell_quote_elvish(path)),
        ShellKind::Posix => format!("cd -- {}\n", shell_quote(path)),
    }
}

/// The navigation command as bytes: on Unix a POSIX or Elvish shell keeps the directory's
/// raw path bytes (a non-UTF-8 name must not be mangled by a lossy display conversion),
/// while other shells take the string form above, as Windows paths always could.
#[cfg(has_engine)]
fn navigation_bytes(kind: ShellKind, dir: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    if matches!(kind, ShellKind::Posix | ShellKind::Elvish) {
        use std::os::unix::ffi::OsStrExt;
        let mut out: Vec<u8> = if kind == ShellKind::Elvish {
            b"cd ".to_vec()
        } else {
            b"cd -- ".to_vec()
        };
        out.extend(shell_quote_bytes(
            dir.as_os_str().as_bytes(),
            kind == ShellKind::Elvish,
        ));
        out.push(b'\n');
        return out;
    }
    navigation_command(kind, &dir.display().to_string()).into_bytes()
}

/// A path quoted at the byte level for a POSIX shell, or for Elvish when `elvish`: plain
/// bytes stay plain, anything else is single-quoted — POSIX-escaped (`'\''`), or with
/// quotes doubled for Elvish, whose single-quoted strings are literal.
#[cfg(has_engine)]
fn shell_quote_bytes(path: &[u8], elvish: bool) -> Vec<u8> {
    let plain = !path.is_empty()
        && path.iter().all(|&b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_vec();
    }
    let mut out = vec![b'\''];
    for &b in path {
        if b == b'\'' {
            if elvish {
                // Elvish single quotes are literal (backslashes included); a doubled
                // quote is the only escape.
                out.extend(b"''");
            } else {
                out.extend(b"'\\''");
            }
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// A path quoted for Elvish: plain paths stay plain, anything else is single-quoted with
/// embedded quotes doubled — Elvish single-quoted strings are literal, backslashes
/// included, so doubling is the only escape.
#[cfg(has_engine)]
fn shell_quote_elvish(path: &str) -> String {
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
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for PowerShell (a pane's Windows shell, and PowerShell wherever it runs):
/// plain paths stay plain, anything else is single-quoted with embedded quotes doubled,
/// which is PowerShell's escape. A comma is never plain: unquoted it would separate
/// arguments, and under `-LiteralPath` a quoted path is one path however it is spelled.
#[cfg(has_engine)]
fn shell_quote_windows(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~' | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', "''"))
}

/// A path quoted for the command processor: plain paths stay plain, anything else is
/// double-quoted, the quoting `cmd` reads.
#[cfg(has_engine)]
fn shell_quote_cmd(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'+' | b'=' | b':' | b'.' | b'/' | b'-' | b'~' | b'\\'
                )
        });
    if plain {
        return path.to_owned();
    }
    format!("\"{path}\"")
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

#[cfg(all(test, has_engine))]
mod tests {
    use super::*;

    #[test]
    fn navigation_is_written_in_each_shells_own_form() {
        assert_eq!(
            navigation_command(ShellKind::Posix, "/home/me/my folder"),
            "cd -- '/home/me/my folder'\n"
        );
        assert_eq!(
            navigation_command(ShellKind::PowerShell, r"C:\Users\me\my folder"),
            "Set-Location -LiteralPath 'C:\\Users\\me\\my folder'\n"
        );
        // `/d` is what makes a drive change stick in `cmd`.
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\my folder"),
            "cd /d \"D:\\my folder\"\n"
        );
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\plain"),
            "cd /d D:\\plain\n"
        );
        // Elvish takes no `--`, and its single quotes are literal: quotes double,
        // backslashes pass through untouched.
        assert_eq!(
            navigation_command(ShellKind::Elvish, "/home/me/my folder"),
            "cd '/home/me/my folder'\n"
        );
        assert_eq!(
            navigation_command(ShellKind::Elvish, "it's"),
            "cd 'it''s'\n"
        );
        assert_eq!(navigation_command(ShellKind::Elvish, r"a\b"), "cd 'a\\b'\n");
    }

    #[cfg(unix)]
    #[test]
    fn navigation_bytes_keep_non_utf8_unix_names() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        use std::path::PathBuf;
        let dir = PathBuf::from(OsString::from_vec(b"/tmp/a\xffb".to_vec()));
        assert_eq!(
            navigation_bytes(ShellKind::Posix, &dir),
            b"cd -- '/tmp/a\xffb'\n".to_vec()
        );
        let dir = PathBuf::from(OsString::from_vec(b"/tmp/a\xff b".to_vec()));
        assert_eq!(
            navigation_bytes(ShellKind::Elvish, &dir),
            b"cd '/tmp/a\xff b'\n".to_vec()
        );
    }

    #[test]
    fn powershell_paths_with_commas_and_wildcards_stay_one_literal_path() {
        assert_eq!(shell_quote_windows(r"C:\plain\folder"), r"C:\plain\folder");
        assert_eq!(shell_quote_windows("a,b"), "'a,b'");
        assert_eq!(shell_quote_windows("a[1]"), "'a[1]'");
        assert_eq!(shell_quote_windows("it's"), "'it''s'");
    }
}
