//! Whether the pane shows, how tall it is, and what a drag through its minimum does. The grid,
//! the shell and the frame live beside this module; nothing here touches any of them.

use std::path::PathBuf;
#[cfg(has_engine)]
use std::time::Duration;
use std::time::Instant;

use super::{COLLAPSE_DRAG, MAX_HEIGHT, MIN_HEIGHT, Terminal};
#[cfg(has_engine)]
use crate::engine::{ShellFamily, ShellKind};
use crate::grid::Frame;
#[cfg(has_engine)]
use nav::{fish_navigation_bytes, navigation_bytes};

#[cfg(has_engine)]
mod nav;

/// How long a pane keeps draining after the shell exits before reporting the exit even if a
/// background child keeps the queue non-empty.
#[cfg(has_engine)]
const EXIT_DRAIN_LIMIT: Duration = Duration::from_millis(100);

/// Bounds the final drain after the shell exits: bytes already queued get a short grace period
/// to deliver their last clipboard and notification reports, then the exit is reported anyway.
#[cfg(has_engine)]
#[derive(Default)]
pub(super) struct ExitDrain {
    deadline: std::cell::Cell<Option<Instant>>,
}

#[cfg(has_engine)]
impl ExitDrain {
    pub(super) fn ready(&self, exited: bool, queued: usize, now: Instant) -> bool {
        if !exited {
            self.deadline.set(None);
            return false;
        }
        if queued == 0 {
            self.deadline.set(None);
            return true;
        }
        let deadline = self.deadline.get().unwrap_or_else(|| {
            let deadline = now + EXIT_DRAIN_LIMIT;
            self.deadline.set(Some(deadline));
            deadline
        });
        now >= deadline
    }

    pub(super) fn reset(&self) {
        self.deadline.set(None);
    }
}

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
        self.hover = None;
        self.hover_cell = None;
        self.link_press = false;
        self.last_press = None;
        self.blink_on = true;
        self.blink_at = Instant::now();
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
        self.notes.clear();
        self.search = None;
        self.ended = false;
        #[cfg(has_engine)]
        self.exit_drain.reset();
        self.opened = false;
        self.resizing = false;
        self.last_resize = None;
        self.applied = None;
        self.error = None;
        self.notice = None;
    }

    /// Whether the shell behind the pane has exited, which closes the pane: a dead shell has no
    /// prompt to type at, and opening the pane again starts a fresh one.
    pub fn shell_exited(&self) -> bool {
        if self.ended {
            return true;
        }
        #[cfg(has_engine)]
        if let Some(engine) = &self.engine {
            return self.exit_drain.ready(
                engine.shell_exited(),
                engine.stats().queued,
                Instant::now(),
            );
        }
        false
    }

    /// Shows the pane in `dir`, starting a shell there the first time and keeping the one it
    /// already has — brought to `dir` first when it is somewhere else: "Open Terminal Here"
    /// means here, and a shell resurfaced in the folder it started in is a pane that ignored
    /// the command it was just given.
    pub fn open(&mut self, dir: PathBuf) {
        self.open_inner(dir, true, true);
    }

    /// Opens the pane in `dir` for an explicit "open here": a running session already showing
    /// is taken to `dir` when it safely can be (see [`follow`](Terminal::follow)), and replaced
    /// by a fresh shell in `dir` when it cannot — the shell is busy, its line is half typed,
    /// or its quoting is unknown. A pane that was not already open with a session keeps the
    /// first-open path unchanged.
    pub fn open_here(&mut self, dir: PathBuf) {
        if self.open && self.has_session() {
            if self.follow(&dir) {
                self.set_focus(true);
                return;
            }
            self.close();
        }
        self.open(dir);
    }

    /// Whether a shell session is running behind the pane, showing or collapsed.
    pub fn has_session(&self) -> bool {
        #[cfg(has_engine)]
        {
            self.engine.is_some()
        }
        #[cfg(not(has_engine))]
        {
            false
        }
    }

    /// Takes a running shell to `dir` when it safely can go: it is at an empty prompt — the
    /// OSC 133 mark seen, nothing typed since, no command running, no mouse-tracking program
    /// in front of it — and its quoting is known. Says whether the shell is in `dir` (already
    /// there, or typed there); a declined follow types nothing and leaves the shell where it
    /// is. With no session there is nothing to take anywhere, and this says so.
    pub fn follow(&mut self, dir: &std::path::Path) -> bool {
        #[cfg(has_engine)]
        {
            self.follow_to(dir)
        }
        #[cfg(not(has_engine))]
        {
            let _ = dir;
            false
        }
    }

    /// Shows the pane in `dir`, starting a shell there the first time and keeping the one it
    /// already has — brought to `dir` first when it is somewhere else: "Open Terminal Here"
    /// means here, and a shell resurfaced in the folder it started in is a pane that ignored
    /// the command it was just given. `follow` is for the explicit opens (the row menu, the
    /// command bar, the toggle): bringing the pane back with a drag must not type a `cd` into
    /// whatever program happens to be running.
    fn open_inner(&mut self, dir: PathBuf, follow: bool, focus: bool) {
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
        if follow && self.engine.is_some() && !self.follow_to(&dir) {
            // The follow declined — no prompt mark yet, a program running, a half-typed
            // line, unknown quoting — so there is no safe way to take this shell to `dir`.
            // An explicit open still has to land in `dir` (the same guarantee `open_here`
            // gives), so the un-followable session is replaced by a fresh shell there
            // instead of resurfacing in the folder it started in. A shell already in
            // `dir` makes `follow_to` say true and is kept; the drag path passes
            // `follow = false` and never reaches this.
            self.close();
            self.open = true;
            self.fresh = true;
            self.pending = Some(dir);
        }
        if focus {
            self.set_focus(true);
        }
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
    /// (OSC 7) a folder other than `dir` and sits at an empty prompt. A program holding
    /// the mouse has the terminal's input, so nothing is typed at it; a shell that never
    /// reported its folder — or never marked a prompt (OSC 133), still has a half-typed
    /// line, or runs a command, or quotes paths in a syntax this pane does not know — is
    /// left where it is rather than guessed at. Says whether the shell is in `dir`
    /// afterwards: already there counts, declined does not. The already-there shortcut
    /// needs an actual report: the spawn folder seeds `pwd`, and a shell that never
    /// reports OSC 7 keeps that seed after a manual `cd`, so an unreported match falls
    /// through to the prompt and quoting gates — a decline there is what makes
    /// `open_here` replace the shell instead of trusting the seed. The command itself is
    /// written in the shell kind's own navigation syntax (PowerShell, `cmd`, Elvish), and
    /// a POSIX-kind shell's quoting family decides between POSIX and fish quoting, with
    /// an unknown family declining.
    #[cfg(has_engine)]
    fn follow_to(&mut self, dir: &std::path::Path) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            return false;
        };
        // Parse whatever is queued first: a typed character's echo and a command's end mark
        // are prompt state, and both may still be sitting in the reader's queue.
        engine.drain();
        if engine.shell_exited() {
            return false;
        }
        let Some(pwd) = engine.pwd() else {
            return false;
        };
        if pwd == dir && engine.pwd_reported() {
            return true;
        }
        if engine.mouse_tracking() {
            return false;
        }
        // One probe carries both readiness readings: the engine's (primary screen, OSC 133
        // prompt, nothing typed on its line) and the pane's (the same mark tracked across
        // queued input, so a follow-up `cd` never extends a half-typed line).
        let probe = engine.prompt_probe();
        if !probe.ready || probe.input_since_prompt || probe.cursor_input {
            return false;
        }
        let kind = engine.shell_kind();
        let command = match kind {
            ShellKind::Posix => match engine.shell_family() {
                ShellFamily::Fish => fish_navigation_bytes(dir),
                ShellFamily::Posix => navigation_bytes(kind, dir),
                // An unknown POSIX-kind shell (`nu`, `xonsh`, ...): quoting guessed at
                // is a mistyped `cd`.
                ShellFamily::Other => return false,
            },
            // Kinds with a navigation syntax of their own (Elvish, PowerShell, `cmd`)
            // are known quoting even though `family_of` leaves them `Other`.
            _ => navigation_bytes(kind, dir),
        };
        engine.write_follow(&command);
        self.scroll_to_bottom();
        true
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
        self.open_inner(dir, false, false);
        self.opened = true;
        self.set_focus(false);
        self.set_height(height);
    }

    /// Starts a drag gesture: nothing has been shown yet, so releasing it while the pane is
    /// collapsed is a click. A drag that opens the pane marks itself with [`did_open`]. It
    /// also starts the resize throttle (see `resize.rs`): from here the poll applies a new
    /// grid size to the engine at most once per interval until [`end_drag`](Terminal::end_drag),
    /// instead of once per pointer move.
    pub fn begin_drag(&mut self) {
        self.opened = false;
        self.resizing = true;
        self.last_resize = None;
    }

    /// Ends the drag gesture on release (cancelled or not): the next poll applies the size
    /// the pointer let go at, whatever the resize throttle's clock says.
    pub fn end_drag(&mut self) {
        self.resizing = false;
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

#[cfg(all(test, has_engine))]
mod quote_tests {
    use super::nav::{Quote, quote_str};

    #[test]
    fn plain_paths_stay_plain() {
        assert_eq!(
            quote_str("/tmp/plain-dir_1", Quote::Posix),
            "/tmp/plain-dir_1"
        );
        assert_eq!(
            quote_str("/tmp/plain-dir_1", Quote::Fish),
            "/tmp/plain-dir_1"
        );
    }

    #[test]
    fn posix_paths_quote_the_posix_way() {
        assert_eq!(quote_str("/tmp/a b", Quote::Posix), "'/tmp/a b'");
        assert_eq!(quote_str("/tmp/a'b", Quote::Posix), "'/tmp/a'\\''b'");
    }

    #[test]
    fn fish_paths_escape_inside_single_quotes() {
        assert_eq!(quote_str("/tmp/a b", Quote::Fish), "'/tmp/a b'");
        assert_eq!(quote_str("/tmp/a'b", Quote::Fish), "'/tmp/a\\'b'");
        // A backslash before a quote must not end the string early either.
        assert_eq!(quote_str("/tmp/a\\'b", Quote::Fish), "'/tmp/a\\\\\\'b'");
        assert_eq!(quote_str("/tmp/a\\b", Quote::Fish), "'/tmp/a\\\\b'");
    }
}

#[cfg(all(test, has_engine))]
mod follow_tests {
    use std::path::Path;
    use std::sync::Arc;

    use rune::Waker;

    use super::Terminal;
    use crate::engine::Engine;

    /// A pane with a spawned shell seeded in `dir` and nothing fed to it: no OSC 7, no prompt
    /// mark — the state of an OSC 7-less shell that has not been touched since it started.
    fn seeded(dir: &Path) -> Terminal {
        let wake: Waker = Arc::new(|| {});
        let engine = Engine::spawn(dir, 40, 10, (8.0, 16.0), 2.0, crate::theme(true), wake)
            .expect("a shell on a pty");
        let mut term = Terminal::new();
        term.open(dir.to_path_buf());
        term.engine = Some(engine);
        term
    }

    /// The seeded spawn folder equalling the target is not "already there": unreported, the
    /// equality falls through to the prompt gate, declines, and `open_here` replaces the
    /// shell with a fresh one in the target instead of keeping a shell a manual `cd` may
    /// have moved elsewhere.
    #[test]
    fn an_unreported_seed_declines_and_open_here_replaces_the_shell() {
        let dir = std::env::temp_dir();
        let mut term = seeded(&dir);
        assert!(
            term.engine
                .as_ref()
                .is_some_and(|engine| !engine.pwd_reported()),
            "nothing has reported a directory yet"
        );
        assert!(
            !term.follow(&dir),
            "the seed matching the target must not shortcut the gates"
        );

        term.open_here(dir.clone());
        assert!(
            !term.has_session(),
            "the declined shell was replaced, to start fresh in the target"
        );
        assert!(term.is_open(), "and the pane still opened");
    }

    /// Once the shell has reported the target folder itself, already-there counts again —
    /// no prompt mark needed, because the report is the shell saying where it is.
    #[test]
    fn a_reported_match_shortcuts_the_gates() {
        let dir = std::env::temp_dir();
        let mut term = seeded(&dir);
        term.engine
            .as_mut()
            .expect("the seeded shell")
            .feed(format!("\x1b]7;file://{}\x07", dir.display()).as_bytes());
        assert!(
            term.engine.as_ref().is_some_and(Engine::pwd_reported),
            "the fed OSC 7 is the report"
        );
        assert!(
            term.follow(&dir),
            "reported as already in the target, the shell stays"
        );
        assert!(term.has_session(), "the same shell is kept");
        term.close();
    }

    #[test]
    fn an_exited_shell_is_not_already_there() {
        let dir = std::env::temp_dir();
        let mut term = seeded(&dir);
        term.engine
            .as_mut()
            .expect("the seeded shell")
            .feed(format!("\x1b]7;file://{}\x07", dir.display()).as_bytes());
        assert!(term.follow(&dir), "reported as already there while running");
        term.engine
            .as_mut()
            .expect("the seeded shell")
            .write(b"exit\r");
        let mut exited = false;
        for _ in 0..240 {
            term.engine.as_mut().expect("the seeded shell").drain();
            if term.engine.as_ref().is_some_and(Engine::shell_exited) {
                exited = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(exited, "the shell exited");
        assert!(
            !term.follow(&dir),
            "an exited shell is not already in the target"
        );
        term.close();
    }
}

#[cfg(all(test, has_engine))]
mod tests {
    use super::nav::{
        fish_navigation_bytes, navigation_bytes, navigation_command, shell_quote_windows,
    };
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
        // `/d` is what makes a drive change stick in `cmd`, and every character `cmd` would
        // read as syntax is caret-escaped.
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\my folder"),
            "cd /d D:\\my^ folder\n"
        );
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\plain"),
            "cd /d D:\\plain\n"
        );
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\a%PATH%b"),
            "cd /d D:\\a^%PATH^%b\n"
        );
        assert_eq!(
            navigation_command(ShellKind::Cmd, r"D:\a&b!c"),
            "cd /d D:\\a^&b^!c\n"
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
        assert_eq!(
            fish_navigation_bytes(&dir),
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

    #[test]
    fn a_pending_start_survives_a_missing_waker_and_retries() {
        let dir = std::env::temp_dir();
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.open(dir);
        term.drain(None, theme);
        assert!(term.error.is_some(), "the missing waker is reported");
        assert!(
            term.pending.is_some(),
            "the start folder is kept for a retry"
        );
        let wake: rune::Waker = std::sync::Arc::new(|| {});
        term.drain(Some(&wake), theme);
        assert!(term.engine.is_some(), "the retry started the shell");
        assert!(term.pending.is_none());
        assert!(term.error.is_none());
        term.close();
    }

    #[test]
    fn a_failed_retry_requests_a_redraw_when_the_error_changes() {
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.open(std::env::temp_dir());
        term.error = Some("an earlier failure".to_owned());
        let retry = term.drain(None, theme);
        assert_eq!(
            term.error.as_deref(),
            Some("The window is not ready for a terminal yet."),
            "the failed retry replaces the recorded error"
        );
        assert!(
            retry.redraw,
            "the changed error asks for a redraw even without a blink"
        );
        let again = term.drain(None, theme);
        assert!(
            !again.redraw,
            "an unchanged error does not ask for a redraw"
        );
    }

    #[test]
    fn escape_dismisses_a_link_error_without_closing_the_pane() {
        use crate::grid::Line;
        use rune::{Key, KeyEvent, Mods};

        let escape = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        let mut term = Terminal::new();
        term.show_for_test(Frame {
            lines: vec![Line::default()],
            ..Frame::default()
        });
        term.error = Some("Couldn’t open the link.".to_owned());
        assert!(term.key(&escape), "Escape dismisses the error");
        assert!(term.error.is_none(), "the overlay is cleared");
        assert!(term.is_open(), "the pane stays open");
        assert!(
            !term.key(&escape),
            "the next Escape is not consumed by an error"
        );

        let mut starting = Terminal::new();
        starting.open = true;
        starting.error = Some("The window is not ready for a terminal yet.".to_owned());
        assert!(
            !starting.key(&escape),
            "a start error with no frame is not dismissed"
        );
        assert!(starting.error.is_some());
    }

    #[test]
    fn post_exit_draining_is_bounded() {
        let drain = ExitDrain::default();
        let start = Instant::now();
        assert!(
            !drain.ready(true, 10, start),
            "queued bytes get a grace period"
        );
        assert!(!drain.ready(true, 5, start + EXIT_DRAIN_LIMIT / 2));
        assert!(
            drain.ready(true, 1, start + EXIT_DRAIN_LIMIT),
            "the grace period ends even if bytes remain"
        );
        drain.reset();
        assert!(
            !drain.ready(true, 1, start + EXIT_DRAIN_LIMIT * 2),
            "a reset starts a fresh grace period"
        );
        assert!(
            drain.ready(true, 0, start),
            "an empty queue reports immediately"
        );
        assert!(
            !drain.ready(false, 10, start),
            "a running shell is not exited"
        );
    }

    #[test]
    fn collapse_and_close_clear_pointer_and_click_state() {
        let mut term = Terminal::new();
        term.open = true;
        term.hover = Some((0, 0, 3));
        term.hover_cell = Some((1, 0));
        term.link_press = true;
        term.last_press = Some((Instant::now(), (1, 0), 2));
        term.blink_on = false;
        term.collapse();
        assert_eq!(term.hover, None);
        assert_eq!(term.hover_cell, None);
        assert!(!term.link_press);
        assert!(term.last_press.is_none());
        assert!(term.blink_on);

        term.opened = true;
        term.resizing = true;
        term.last_resize = Some(Instant::now());
        term.applied = Some((80, 24, 8.0, 16.0, 1.0));
        term.close();
        assert!(!term.opened);
        assert!(!term.resizing);
        assert!(term.last_resize.is_none());
        assert!(term.applied.is_none());
    }
}

#[cfg(all(test, has_engine))]
mod collapsed_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rune::Waker;

    use super::Terminal;
    use crate::engine::Engine;

    #[test]
    fn a_collapsed_shell_exit_keeps_its_final_reports() {
        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let theme = crate::theme(true);
        let mut term = Terminal::new();
        term.open(dir.clone());
        let engine = Engine::spawn(&dir, 40, 10, (8.0, 16.0), 2.0, theme, wake.clone())
            .expect("a shell on a pty");
        term.engine = Some(engine);
        term.open_search();
        term.scroll = 4.0;
        term.collapse();
        let engine = term.engine.as_mut().expect("the shell");
        engine.write(b"exit\r");
        let mut exited = false;
        for _ in 0..240 {
            engine.drain();
            if engine.shell_exited() {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(exited, "the shell exited");
        engine.feed(b"\x1b]52;c;aGVsbG8=\x1b\\\x1b]9;final notice\x07");

        let drain = term.drain(Some(&wake), theme);
        assert!(drain.exited, "the collapsed shell exit is reported");
        assert_eq!(drain.copies, vec!["hello".to_owned()]);
        assert!(
            drain
                .notifications
                .iter()
                .any(|(_, body)| body.contains("final notice")),
            "the final notification survives: {:?}",
            drain.notifications
        );
        assert!(term.search.is_none(), "the search field is cleared");
        assert_eq!(term.scroll, 0.0, "the scroll is reset");
        assert!(term.frame.lines.is_empty(), "the old frame is dropped");
    }
}
