//! The native half of the pane: a shell on a PTY, libghostty-vt holding the screen, and the
//! effects that answer the program. Everything here runs on the app thread except the reader,
//! which only copies bytes into a queue and wakes the window.
//!
//! The modules beside this one divide by whose side of the pipe they are on: `pty` runs the shell
//! and keeps its bytes coming, `screen` reads libghostty's render state into the lines the view
//! draws, and `input` encodes keys, mouse and paste into what the program reads.

mod buffers;
mod find;
mod graphics;
mod input;
mod link;
mod parse;
mod prompt;
mod pty;
mod screen;
mod selection;
mod stats;
mod viewport;

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use buffers::Buffers;
use find::SEARCH_BUDGET;
pub use prompt::PromptProbe;
use pty::Incoming;
pub use pty::{ShellFamily, ShellKind};
pub use stats::Stats;

use ghostty_vt::key::{Encoder as KeyEncoder, Event as EncoderEvent};
use ghostty_vt::mouse;
use ghostty_vt::terminal::{Event, Mode};
use ghostty_vt::{RenderState, Terminal as Vt, TerminalOptions};
use portable_pty::MasterPty;
use rune::{Color, Waker};

use crate::grid::Line;
use crate::shapes::Metrics;
use crate::{Progress, Theme};

/// How much history the terminal keeps above the viewport. libghostty measures this in bytes,
/// not rows, so this is roughly a quarter million lines of plain text.
const MAX_SCROLLBACK: usize = 32 * 1024 * 1024;

/// How many bytes of images the kitty graphics protocol may keep for the pane. libghostty
/// measures the decoded pixels against it and evicts the oldest images; zero disables the
/// protocol, so this is what lets a program draw at all. Ghostty's own default.
const KITTY_IMAGE_STORAGE: u64 = 320 * 1024 * 1024;

const PARSE_CHUNK: usize = 64 * 1024;

const PARSE_BUDGET: Duration = Duration::from_millis(6);

const HOLD_LIMIT: Duration = Duration::from_secs(1);

pub struct Engine {
    kind: ShellKind,
    vt: Vt,
    render: RenderState,
    keys: KeyEncoder,
    mouse: mouse::Encoder,
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Box<dyn Write + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    incoming: Arc<Incoming>,
    parsed: u64,
    parse_time: Duration,
    readback_time: Duration,
    bell: Rc<Cell<bool>>,
    applied: usize,
    cols: u16,
    rows: u16,
    cell: (u32, u32),
    metrics: Metrics,
    title: String,
    exited: bool,
    anchor: Option<(u16, u16)>,
    clicks: u8,
    block: bool,
    theme: Theme,
    scratch: String,
    key_event: EncoderEvent,
    keybuf: Vec<u8>,
    buffers: Buffers,
    lead: Option<Line>,
    trail: Option<Line>,
    edges_at: Option<usize>,
    force_full: bool,
    defaults: Option<(Color, Color)>,
    history: usize,
    tracking: bool,
    keys_stale: bool,
    notifier: Arc<pty::Notifier>,
    events: Vec<Event>,
    clipboard: Vec<String>,
    progress: Option<Progress>,
    notes: Vec<(String, String)>,
    hold: Option<Instant>,
    pwd: Option<PathBuf>,
    reported: bool,
    family: ShellFamily,
    prompt_marked: bool,
    input_since_prompt: bool,
    line_has_input: bool,
    find: Option<ghostty_vt::search::Search>,
    search_pending: bool,
    placements: Option<ghostty_vt::kitty::graphics::PlacementIterator>,
    images: graphics::ImageCache,
}

impl Drop for Engine {
    fn drop(&mut self) {
        pty::close(&self.incoming);
    }
}

impl Engine {
    pub fn spawn(
        dir: &Path,
        cols: u16,
        rows: u16,
        cell: (f32, f32),
        scale: f32,
        theme: Theme,
        wake: Waker,
    ) -> Result<Engine, String> {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let mut vt = Vt::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: MAX_SCROLLBACK,
        })
        .map_err(|err| err.to_string())?;
        let _ = vt
            .set_default_fg_color(Some(theme.fg))
            .and_then(|vt| vt.set_default_bg_color(Some(theme.bg)))
            .and_then(|vt| vt.set_default_cursor_color(Some(theme.cursor)));
        // Programs ask which side of the theme they are drawing on (CSI ? 996 n) and pick their
        // own colours from the answer, as they do in Ghostty.
        vt.set_color_scheme(Some(parse::scheme(theme)));
        // Programs identify the terminal by the name in its XTVERSION answer before they trust it
        // with anything beyond the basics: notcurses, for one, recognizes `ghostty ` and picks
        // its Ghostty heuristics from it. Answering as the core's own `libghostty` looked like an
        // unknown terminal, so the pane answers as Ghostty, whose version the core pins.
        vt.set_xtversion(Some(format!(
            "ghostty {}",
            ghostty_vt::build_info::pinned_version()
        )));
        // The pixel size of a cell as well as the grid's: image placements and the pixel size a
        // program can query (CSI 14/16/18 t, and the in-band reports of mode 2048) are answered
        // in these units, and a terminal that never resized has a cell of no pixels at all.
        let _ = vt.resize(cols, rows, cell.0.max(1.0) as u32, cell.1.max(1.0) as u32);
        let _ = vt.set_kitty_image_storage_limit(KITTY_IMAGE_STORAGE);
        // The file and shared memory mediums, as Ghostty allows them. The temporary-file medium
        // is left at libghostty's default (disabled): the crate's setter for that option passes
        // a bool where the C side reads a string path, and libghostty then copies a path out of
        // the bool's stack slot, which faults in release builds. A `t=t` transmission is refused
        // with an error reply instead. Revisit when the crate's wrapper carries the path.
        let _ = vt
            .set_kitty_image_from_file_allowed(true)
            .and_then(|vt| vt.set_kitty_image_from_shared_mem_allowed(true));
        let _ = ghostty_vt::kitty::graphics::set_png_decoder(Some(Box::new(
            ghostty_vt::kitty::graphics::RustPngDecoder::new(),
        )));

        let bell = Rc::new(Cell::new(false));
        let session = pty::spawn(dir, cols, rows, cell, wake)?;

        let history = vt.scrollback_rows().unwrap_or(0);
        let tracking = vt.is_mouse_tracking().unwrap_or(false);
        Ok(Engine {
            kind: session.kind,
            vt,
            render: RenderState::new().map_err(|err| err.to_string())?,
            keys: KeyEncoder::new().map_err(|err| err.to_string())?,
            mouse: mouse::Encoder::new().map_err(|err| err.to_string())?,
            master: Some(session.master),
            writer: Some(session.writer),
            child: Some(session.child),
            incoming: session.incoming,
            parsed: 0,
            parse_time: Duration::ZERO,
            readback_time: Duration::ZERO,
            bell,
            applied: 0,
            cols,
            rows,
            cell: (cell.0.max(1.0) as u32, cell.1.max(1.0) as u32),
            metrics: Metrics {
                cell: cell.0.max(1.0),
                line: cell.1.max(1.0),
                scale,
            },
            title: String::new(),
            exited: false,
            anchor: None,
            clicks: 0,
            block: false,
            theme,
            scratch: String::new(),
            key_event: EncoderEvent::new().map_err(|err| err.to_string())?,
            keybuf: Vec::new(),
            buffers: Buffers::new().map_err(|err| err.to_string())?,
            lead: None,
            trail: None,
            edges_at: None,
            force_full: true,
            defaults: None,
            history,
            tracking,
            keys_stale: true,
            notifier: session.notifier,
            events: Vec::new(),
            clipboard: Vec::new(),
            progress: None,
            notes: Vec::new(),
            hold: None,
            pwd: Some(dir.to_path_buf()),
            reported: false,
            family: session.family,
            prompt_marked: false,
            input_since_prompt: false,
            line_has_input: false,
            find: None,
            search_pending: false,
            placements: ghostty_vt::kitty::graphics::PlacementIterator::new().ok(),
            images: HashMap::new(),
        })
    }

    /// Parses what the reader brought, sends the replies the program asked for, and says whether
    /// anything the pane draws changed.
    pub fn drain(&mut self) -> bool {
        self.notifier.begin_drain();
        let mut changed = false;
        if self.search_pending {
            self.search_step(SEARCH_BUDGET);
            changed = true;
        }
        if let Some(started) = self.hold
            && started.elapsed() >= HOLD_LIMIT
        {
            self.hold = None;
            let _ = self.vt.set_mode(Mode::SYNC_OUTPUT, false);
            self.force_full = true;
            changed = true;
        }
        let at = Instant::now();
        let mut replies = std::mem::take(&mut self.buffers.replies);
        replies.clear();
        changed |= self.parse(&mut replies, at + PARSE_BUDGET);
        if let Some(writer) = self.writer.as_mut() {
            if !replies.is_empty() {
                let _ = writer.write_all(&replies);
            }
            let _ = writer.flush();
        }
        self.buffers.replies = replies;
        if let Ok(title) = self.vt.title()
            && title != self.title
        {
            self.title = title.to_owned();
            changed = true;
        }
        if !self.exited
            && let Some(child) = self.child.as_mut()
            && let Ok(Some(_)) = child.try_wait()
        {
            self.exited = true;
            changed = true;
        }
        if changed {
            self.keys_stale = true;
            self.history = self.vt.scrollback_rows().unwrap_or(self.history);
            self.tracking = self.vt.is_mouse_tracking().unwrap_or(false);
            self.sync_prompt();
        }
        self.notifier.end_drain(&self.incoming);

        self.parse_time += at.elapsed();
        changed
    }

    /// Ends the shell behind the pane, for a close rather than a collapse that leaves it
    /// running. Dropping the PTY hangs the child up, but a kill is what stops a program that
    /// ignores that.
    ///
    /// The press does not wait for any of it: the PTY handles and the child go to a helper
    /// thread, which signals the shell and closes the descriptors there. Waiting for a process
    /// to go is what a close would otherwise block the press on.
    pub fn kill(&mut self) {
        pty::close(&self.incoming);
        let master = self.master.take();
        let writer = self.writer.take();
        let child = self.child.take();
        if master.is_none() && writer.is_none() && child.is_none() {
            return;
        }
        std::thread::spawn(move || {
            if let Some(mut child) = child {
                let _ = child.kill();
            }
            drop(writer);
            drop(master);
        });
    }

    pub fn take_bell(&self) -> bool {
        self.bell.replace(false)
    }

    /// Text the program put on the clipboard (OSC 52).
    pub fn take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.clipboard)
    }

    /// Progress the running program reported (OSC 9;4), or `None` once it reports none left.
    pub fn progress(&self) -> Option<Progress> {
        self.progress
    }

    /// Notifications the running program sent (OSC 9, OSC 777), oldest first.
    pub fn take_notifications(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.notes)
    }

    /// Whether the running program is holding the screen for synchronized output (mode 2026).
    /// While it is, the pane keeps parsing and leaves the last complete frame on screen.
    pub fn holding(&self) -> bool {
        self.hold.is_some()
    }

    /// Whether the shell behind the pane has exited, so the pane can close itself the way
    /// Ghostty does when its command ends.
    pub fn shell_exited(&self) -> bool {
        self.exited
    }

    /// The directory the running program reported (OSC 7), if it reported one.
    pub fn pwd(&self) -> Option<&Path> {
        self.pwd.as_deref()
    }

    /// Whether the running program has ever reported its directory (OSC 7). Until it has,
    /// [`pwd`](Engine::pwd) is the folder the shell was spawned in, kept because the header and
    /// a new pane's starting folder need a best guess — but a follow-up `cd` must not treat the
    /// guess as where the shell is.
    pub fn pwd_reported(&self) -> bool {
        self.reported
    }

    /// Writes VT bytes straight into the parser, without the PTY, and applies what they raised
    /// the way the parse loop would. Tests use it to put an exact screen in front of the render
    /// path, and an exact clipboard, title or progress report in front of the app.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.vt.vt_write(bytes);
        let mut replies = Vec::new();
        self.absorb_all(&mut replies);
        self.sync_prompt();
        self.history = self.vt.scrollback_rows().unwrap_or(self.history);
        replies
    }

    /// Writes user input to the shell and remembers that it did: input at a prompt means the
    /// line is no longer empty, so a follow-up `cd` must not append itself to what was typed.
    /// Keystrokes mark the same flag in `send_key` (see `input`), and the screen's own input
    /// cells cover what still echoes back, read in `sync_prompt`.
    pub fn write(&mut self, bytes: &[u8]) {
        self.write_inner(bytes, true);
    }

    /// Writes the pane's own follow-up `cd`, which is not user input: typing it must not by
    /// itself take the shell off its prompt (the next prompt cycle resets the mark either way,
    /// and the command's own C/D marks end it).
    pub fn write_follow(&mut self, bytes: &[u8]) {
        self.write_inner(bytes, false);
    }

    fn write_inner(&mut self, bytes: &[u8], user_input: bool) {
        if user_input && !bytes.is_empty() {
            self.input_since_prompt = true;
        }
        if let Some(writer) = self.writer.as_mut() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    /// The quoting family of the shell that was started.
    pub fn shell_family(&self) -> ShellFamily {
        self.family
    }

    /// Applies the theme the app is drawing in, for a switch between light and dark while the
    /// shell is running: the cells resolve against these defaults, and the light/dark answer
    /// programs query moves with them.
    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        let _ = self
            .vt
            .set_default_fg_color(Some(theme.fg))
            .and_then(|vt| vt.set_default_bg_color(Some(theme.bg)))
            .and_then(|vt| vt.set_default_cursor_color(Some(theme.cursor)));
        self.vt.set_color_scheme(Some(parse::scheme(theme)));
        self.force_full = true;
    }

    pub fn mouse_tracking(&self) -> bool {
        self.tracking
    }

    /// The shell family running behind the pane.
    pub fn shell_kind(&self) -> ShellKind {
        self.kind
    }

    /// A fresh frame, for tests. The pane reuses one across frames instead.
    pub fn frame(&mut self) -> crate::grid::Frame {
        let mut out = crate::grid::Frame::default();
        self.fill(&mut out);
        out
    }
}

pub use parse::{directory, progress_of, scheme, trim_trailing};

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
