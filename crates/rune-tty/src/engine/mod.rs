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
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Bytes one parse step hands libghostty, so the frame's time budget can be checked between
/// steps instead of after everything queued has been parsed.
const PARSE_CHUNK: usize = 64 * 1024;

/// How long one frame may spend parsing. Bytes past this wait for the next frame, so a burst
/// costs more frames rather than longer ones: the screen stays at the display's rate and falls
/// behind the shell by at most [`pty::QUEUE_LIMIT`], instead of every frame growing with the
/// backlog and the two chasing each other down.
const PARSE_BUDGET: Duration = Duration::from_millis(6);

/// How long mode 2026 may hold the screen before the pane draws anyway, the way Ghostty caps a
/// synchronized-output hold. The terminal has no clock of its own, so a program that starts a
/// hold and never ends it would otherwise freeze the pane for good.
const HOLD_LIMIT: Duration = Duration::from_secs(1);

pub struct Engine {
    /// The shell family running behind the pane, for the commands the pane types itself.
    kind: ShellKind,
    vt: Vt,
    render: RenderState,
    keys: KeyEncoder,
    mouse: mouse::Encoder,
    /// The shell's process handles. They are options because [`kill`](Engine::kill) hands them
    /// to a helper thread, leaving the engine without a process to talk to.
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Box<dyn Write + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    /// Bytes the reader thread has taken off the PTY and not yet parsed.
    incoming: Arc<Incoming>,
    /// Bytes parsed since the shell started, for the frame-rate and lag measurement.
    parsed: u64,
    /// Time in the parser and in the readback, so a frame can be split by phase.
    parse_time: Duration,
    readback_time: Duration,
    bell: Rc<Cell<bool>>,
    /// How many rows back from the bottom the viewport is drawn, as last told to libghostty.
    applied: usize,
    cols: u16,
    rows: u16,
    cell: (u32, u32),
    /// The cell box and display scale the shapes are computed in, so the cell-filling characters
    /// are drawn one device pixel thick at whatever size the pane is showing.
    metrics: Metrics,
    title: String,
    /// The shell has exited; its status is read once, so the drain stops asking for it.
    exited: bool,
    /// The cell the current selection started at, in viewport coordinates.
    anchor: Option<(u16, u16)>,
    /// How many presses in a row started the selection: a double click selects a word, a
    /// triple click its line, and a drag extends the same way.
    clicks: u8,
    /// Whether the selection is a block over the columns between its ends, which is what
    /// Alt+drag takes, rather than a run of characters.
    block: bool,
    /// The colours the terminal is drawing in, so a theme switch reaches the cells and the
    /// light/dark answer a program can query.
    theme: Theme,
    /// Reused between frames: the grid rebuild writes into these instead of allocating a string
    /// per cell.
    scratch: String,
    key_event: EncoderEvent,
    keybuf: Vec<u8>,
    /// The parse, reply and pointer buffers, reused between frames.
    buffers: Buffers,
    /// The rows just above and just below the viewport, drawn outside the first and last lines
    /// while a fractional scroll shows part of a row at an edge. Without them the strips there
    /// are background that fills in all at once when the viewport steps, which reads as a jump.
    lead: Option<Line>,
    trail: Option<Line>,
    edges_at: Option<usize>,
    /// Set when the viewport, the selection or the size moved: every row is read again.
    force_full: bool,
    /// The default colours the rows in the frame were read in. A program moves them with OSC 10
    /// and 11 without marking a row dirty, and a row keeps the colour it was read in.
    defaults: Option<(Color, Color)>,
    /// Cached libghostty answers, which are otherwise a call per frame, per drag or per key.
    history: usize,
    tracking: bool,
    keys_stale: bool,
    /// Whether the mouse encoder's copy of the terminal's modes is out of date after output.
    mouse_stale: bool,
    /// The pixel size the mouse encoder was last told about, so a drag does not re-set it per
    /// event when the grid and its cell did not change.
    mouse_size: Option<(u32, u32, u32, u32)>,
    /// One wake per batch of output: the reader asks for a frame only when none is pending, and
    /// a drain that left bytes queued asks again.
    pending: Arc<AtomicBool>,
    wake: Waker,
    /// Events libghostty raised for the chunk being parsed, kept between chunks so the parse
    /// loop does not allocate a vector per chunk.
    events: Vec<Event>,
    /// Text the program put on the clipboard (OSC 52), waiting for the app to take it.
    clipboard: Vec<String>,
    /// Progress the running program reported (OSC 9;4), or `None` when it reports none.
    progress: Option<Progress>,
    /// Notifications the running program addressed to the desktop (OSC 9, OSC 777), waiting for
    /// the app to take them.
    notes: Vec<(String, String)>,
    /// When the running program started holding the screen for synchronized output (mode 2026),
    /// or `None` when it is not holding it.
    hold: Option<Instant>,
    /// The directory the running program reported (OSC 7), for the header to fall back to when
    /// the program sets no title. Seeded with the spawn folder, which is only a guess once the
    /// user `cd`s by hand: a shell that never reports OSC 7 keeps the seed stale, so
    /// [`reported`](Engine::pwd_reported) says whether a report ever replaced it.
    pwd: Option<PathBuf>,
    /// Whether the running program has ever reported its directory (OSC 7, absorbed in
    /// `parse`). The seeded `pwd` counts as reported nowhere a follow-up `cd` decides: an
    /// unreported seed falling through the equality shortcut in `follow` is what lets a manual
    /// `cd` in an OSC 7-less shell be seen, by declining into a fresh shell instead.
    reported: bool,
    /// The quoting family of the shell that was started, for a follow-up `cd`.
    family: ShellFamily,
    /// Whether libghostty last reported the cursor at an OSC 133 prompt or input area.
    prompt_marked: bool,
    /// Whether input was written since that prompt began, through [`write`](Engine::write) or
    /// a key in `send_key`: a half-typed command the follow-up `cd` must not append itself to.
    input_since_prompt: bool,
    /// Whether the cursor line holds typed input cells, as last read off the screen.
    line_has_input: bool,
    /// The search over the screen and its history, while the pane's search field is open.
    find: Option<ghostty_vt::search::Search>,
    /// Whether that search has more of the scrollback to walk through.
    search_pending: bool,
    /// Whether a completed search should scroll its selected match into view. A search the user
    /// started does; a refresh after output keeps the viewport where the user left it.
    search_scroll: bool,
    /// The kitty graphics placements, walked when a frame is read back.
    placements: Option<ghostty_vt::kitty::graphics::PlacementIterator>,
    /// Decoded pixels per placed image id, with the image generation they were read at.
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
        // in these units, and a terminal that never resized has a cell of no pixels at all. A
        // cell is a whole number of device pixels, so the display scale applies here as it does
        // in `resize`.
        let cell_px = (cell.0.max(1.0) * scale).round().max(1.0) as u32;
        let line_px = (cell.1.max(1.0) * scale).round().max(1.0) as u32;
        let _ = vt.resize(cols, rows, cell_px, line_px);
        // Kitty graphics: the image storage, every transmission medium the protocol defines (the
        // escape-code payload, files, temporary files and shared memory), the PNG decoder
        // libghostty calls for `f=100` payloads, and the same storage limit Ghostty sets. The
        // protocol itself, chunked transmits and deletes included, is libghostty's; the pane
        // reads the placements back in `read_images`.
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
        let session = pty::spawn(dir, cols, rows, (cell_px, line_px), wake.clone())?;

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
            cell: (cell_px, line_px),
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
            mouse_stale: true,
            mouse_size: None,
            pending: session.pending,
            wake,
            events: Vec::new(),
            clipboard: Vec::new(),
            progress: None,
            notes: Vec::new(),
            hold: None,
            // The shell starts in `dir`, so that is its folder until an OSC 7 says otherwise:
            // the header and a later "open here" follow from a known place, not a guess.
            pwd: Some(dir.to_path_buf()),
            reported: false,
            family: session.family,
            prompt_marked: false,
            input_since_prompt: false,
            line_has_input: false,
            find: None,
            search_pending: false,
            search_scroll: false,
            placements: ghostty_vt::kitty::graphics::PlacementIterator::new().ok(),
            images: HashMap::new(),
        })
    }

    /// Parses what the reader brought, sends the replies the program asked for, and says whether
    /// anything the pane draws changed.
    pub fn drain(&mut self) -> bool {
        self.pending.store(false, Ordering::Release);
        let mut changed = false;
        // A search that is still walking the scrollback takes another bounded step, and the
        // rows it has found so far are already in the frame.
        if self.search_pending {
            self.search_step(SEARCH_BUDGET);
            changed = true;
        }
        // A hold that ran past its limit is let go before anything else: a frame never drawn is
        // worse than one drawn mid-sequence, and the program has had its second.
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
        let parsed = self.parse(&mut replies, at + PARSE_BUDGET);
        changed |= parsed;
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
            // The modes and the page list only move when bytes did.
            self.keys_stale = true;
            self.mouse_stale = true;
            self.history = self.vt.scrollback_rows().unwrap_or(self.history);
            self.tracking = self.vt.is_mouse_tracking().unwrap_or(false);
            // The prompt mark moves with the bytes too (OSC 133): sampled here, between
            // chunks of output, so a command's C/D and the next prompt's A are each seen.
            self.sync_prompt();
        }
        // A search that already caught up only learns the new screen from `feed`: its matches
        // and counts would otherwise describe the screen as it was before these bytes. A search
        // the user started keeps its auto-scroll; a refresh keeps the viewport where it is.
        if parsed && self.find.is_some() {
            if let Some(find) = self.find.as_mut() {
                let _ = find.feed(&self.vt);
            }
            if !self.search_pending {
                self.search_scroll = false;
                self.search_pending = true;
                self.search_step(SEARCH_BUDGET);
            }
            changed = true;
        }
        // Bytes left over from the budget, and bytes that arrived while this drain ran, get the
        // next frame, not the one after. Clear pending unconditionally, before looking at what
        // is left: a push that landed during this drain was already consumed above, so the queue
        // reads empty here and a clear tied to bytes remaining would never run, leaving its
        // false->true swap set to swallow the next push's wake. The ordering is safe either way
        // round: a push completed before the store is visible to the len() lock below, so its
        // bytes either still queue (and we wake) or were consumed (and the store clears their
        // swap); a push after the store swaps false->true and wakes itself. The wake is not
        // recorded as pending: leaving the flag set for it would swallow every reader wake
        // after it.
        self.pending.store(false, Ordering::Release);
        if self.incoming.len() > 0 {
            (self.wake)();
        }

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
    /// path, and an exact clipboard, title or progress report in front of the app. The modes,
    /// history and an open search are refreshed too, as a drain would.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.vt.vt_write(bytes);
        let mut replies = Vec::new();
        self.absorb_all(&mut replies);
        self.sync_prompt();
        // The parse loop refreshes the history count from the same place, and a test that scrolls
        // the viewport needs it to have moved with the bytes it fed. The modes and the search
        // follow the same rule, so a test sees what a frame's drain would.
        self.keys_stale = true;
        self.mouse_stale = true;
        self.history = self.vt.scrollback_rows().unwrap_or(self.history);
        self.tracking = self.vt.is_mouse_tracking().unwrap_or(false);
        if self.find.is_some() {
            if let Some(find) = self.find.as_mut() {
                let _ = find.feed(&self.vt);
            }
            if !self.search_pending {
                self.search_scroll = false;
                self.search_pending = true;
                self.search_step(SEARCH_BUDGET);
            }
        }
        // The replies the query asked for, which a test has no pty to write them to. Tests that
        // are only feeding output are free to drop them.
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
    pub fn set_theme(&mut self, theme: Theme) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        let _ = self
            .vt
            .set_default_fg_color(Some(theme.fg))
            .and_then(|vt| vt.set_default_bg_color(Some(theme.bg)))
            .and_then(|vt| vt.set_default_cursor_color(Some(theme.cursor)));
        self.vt.set_color_scheme(Some(parse::scheme(theme)));
        self.force_full = true;
        true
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

// The report parsers live with the parse loop; the tests reach them through here.
pub use parse::{directory, progress_of, scheme, trim_trailing};

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use rune::{Key, KeyEvent, Mods};

    fn spawned(dir: &Path) -> Engine {
        let wake: Waker = Arc::new(|| {});
        Engine::spawn(dir, 40, 10, (8.0, 16.0), 2.0, crate::theme(true), wake)
            .expect("a shell on a pty")
    }

    fn key(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    /// The cell is a whole number of device pixels from the first frame: at a scale of two the
    /// VT and the PTY are given twice the logical cell, not the logical size the pane measured.
    #[test]
    fn the_spawned_cell_uses_device_pixel_metrics() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        assert_eq!(engine.cell, (16, 32), "8x16 points at scale two");
        assert!(
            !engine.resize(40, 10, (8.0, 16.0), 2.0),
            "the same geometry is not a resize"
        );
        assert_eq!(
            engine.cell,
            (16, 32),
            "and the device-pixel cell stays in place"
        );
        engine.kill();
    }

    /// Switching the app between light and dark while the shell runs has to ask the pane for a
    /// frame; an unchanged theme asks for none.
    #[test]
    fn switching_theme_asks_for_a_redraw_once() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        let dark = crate::theme(true);
        let light = crate::theme(false);
        assert_ne!(dark, light, "the two themes differ");
        assert!(engine.set_theme(light), "the switch moved the colours");
        assert!(!engine.set_theme(light), "the same theme is a no-op");
        engine.kill();
    }

    /// Feeding output applies the terminal's modes the way a drain does, so a test sees mouse
    /// tracking turn on and off with the bytes it fed.
    #[test]
    fn feed_refreshes_tracking_like_a_drain() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        assert!(!engine.mouse_tracking());
        engine.feed(b"\x1b[?1000h");
        assert!(
            engine.mouse_tracking(),
            "mouse tracking follows the fed mode"
        );
        engine.feed(b"\x1b[?1000l");
        assert!(!engine.mouse_tracking(), "and turns off again");
        engine.kill();
    }

    /// A match in the scrollback is brought to the top of the viewport, the way Ghostty's search
    /// places it; the row is the first one the frame draws, not one at the bottom edge.
    #[test]
    fn searching_scrollback_puts_the_match_at_the_top_of_the_viewport() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        let mut screen = String::from("\x1b[2J\x1b[H");
        for row in 0..25 {
            if row > 0 {
                screen.push_str("\r\n");
            }
            if row == 10 {
                screen.push_str("line-10 needle");
            } else {
                screen.push_str(&format!("line-{row:02}"));
            }
        }
        engine.feed(screen.as_bytes());
        assert!(
            engine.scrollback() >= 15,
            "25 lines at 10 rows leave scrollback to search"
        );
        assert!(engine.search("needle"));
        let frame = engine.frame();
        assert_eq!(
            frame.lines[0].text.trim_end(),
            "line-10 needle",
            "the match sits on the first viewport row"
        );
        engine.kill();
    }

    /// A match already inside the visible rows keeps the viewport where it is: a walk to a
    /// match on screen does not move the rows under the reader. A match outside the viewport
    /// still moves the viewport so the match is on its first row.
    #[test]
    fn searching_keeps_the_offset_when_the_match_is_already_visible() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        let mut screen = String::from("\x1b[2J\x1b[H");
        for row in 0..25 {
            if row > 0 {
                screen.push_str("\r\n");
            }
            if row == 14 {
                screen.push_str("line-14 needle");
            } else {
                screen.push_str(&format!("line-{row:02}"));
            }
        }
        engine.feed(screen.as_bytes());
        assert!(engine.set_scroll(5), "the viewport sits off the tail");
        assert!(engine.search("needle"));
        assert_eq!(
            engine.scroll_position(),
            5,
            "a match already inside the viewport keeps the offset"
        );
        let frame = engine.frame();
        assert_eq!(frame.lines[0].text.trim_end(), "line-10");
        assert_eq!(frame.lines[4].text.trim_end(), "line-14 needle");

        // A match above the visible rows still scrolls so it sits on the first row.
        assert!(engine.search("line-02"));
        assert_eq!(
            engine.scroll_position(),
            13,
            "the match above the viewport is brought to the top"
        );
        assert_eq!(engine.frame().lines[0].text.trim_end(), "line-02");
        engine.kill();
    }

    /// A search over an open field learns about output only from a feed: new matches must be
    /// found and drawn without applying the query again.
    #[test]
    fn output_while_searching_refreshes_the_matches() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b[2J\x1b[Hneedle\r\n");
        assert!(engine.search("needle"));
        assert_eq!(engine.search_count(), Some((1, Some(0))));
        engine.feed(b"\r\nneedle again");
        let (count, selected) = engine.search_count().expect("the search is complete");
        assert_eq!(count, 2, "the new output holds another match");
        assert!(selected.is_some(), "a match stays selected");
        let drawn: usize = engine
            .frame()
            .lines
            .iter()
            .map(|line| line.matches.len())
            .sum();
        assert_eq!(drawn, 2, "both matches draw on the screen");
        engine.kill();
    }

    /// OSC 7 percent escapes must be two hexadecimal digits and must decode to UTF-8: `+` is
    /// not a hex digit (though `from_str_radix` accepts it), and bytes that do not decode name
    /// no path at all.
    #[test]
    fn directory_decoding_rejects_non_hex_and_invalid_utf8_escapes() {
        use std::path::PathBuf;

        assert_eq!(
            directory("file:///tmp/a%20b"),
            Some(PathBuf::from("/tmp/a b"))
        );
        assert_eq!(
            directory("file:///tmp/%+f"),
            Some(PathBuf::from("/tmp/%+f")),
            "`+` is literal, not a control byte"
        );
        assert_eq!(
            directory("file:///tmp/100%"),
            Some(PathBuf::from("/tmp/100%")),
            "a trailing percent is literal"
        );
        assert_eq!(
            directory("file:///tmp/%FF"),
            None,
            "bytes that are not UTF-8 name no path"
        );
        assert_eq!(
            directory("kitty-shell-cwd:///tmp/%FF"),
            None,
            "an encoded kitty URI path that is not UTF-8 names no path either"
        );
        assert_eq!(
            directory("/tmp/%FF"),
            Some(PathBuf::from("/tmp/%FF")),
            "a bare path is kept as written, literal percent sequences included"
        );
        assert_eq!(
            directory("/tmp/a%20b"),
            Some(PathBuf::from("/tmp/a%20b")),
            "a bare path is not percent-decoded"
        );
    }

    /// The spawn folder seeds `pwd` for the header and a new pane's guess, but it is not a
    /// report: only an OSC 7 the shell actually sends marks the directory reported, which is
    /// what a follow-up `cd` trusts.
    #[test]
    fn the_seeded_pwd_is_unreported_until_osc7_says_so() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        assert_eq!(engine.pwd(), Some(dir.as_path()), "seeded at spawn");
        assert!(!engine.pwd_reported(), "a seed is not a report");

        let other = dir.join("elsewhere");
        engine.feed(format!("\x1b]7;file://{}\x07", other.display()).as_bytes());
        assert_eq!(engine.pwd(), Some(other.as_path()));
        assert!(engine.pwd_reported(), "OSC 7 replaced the seed");
        engine.kill();
    }

    /// A key typed at the prompt marks input since the prompt began, before any echo comes
    /// back: letters and Enter (and arrows, which encode non-empty too) close the prompt gate
    /// a follow-up `cd` is typed through, until the next prompt cycle.
    #[test]
    fn send_key_marks_input_since_the_prompt() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.at_prompt(), "an empty marked prompt is followable");

        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(
            !engine.at_prompt(),
            "a typed letter closes the gate at once, echo or no echo"
        );

        engine.feed(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.at_prompt(), "the next empty prompt reopens it");
        assert!(engine.send_key(&key(Key::Enter)));
        assert!(!engine.at_prompt(), "Enter counts as input too");
        engine.kill();
    }

    /// `read_edge(true)` trusts `snapshot.rows() - 1` as the row iterator's last index, the
    /// correspondence `fill_into` already walks `0..rows` on: at a scrolled-back viewport it
    /// must return the viewport's last row, not an earlier one, and `fetch_edges` must land
    /// its lead and trail on the rows just outside the viewport.
    #[test]
    fn read_edge_selects_first_and_last_viewport_rows() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        // 25 known lines in a 40x10 grid: the bottom viewport holds lines 15..=24.
        let mut screen = String::from("\x1b[2J\x1b[H");
        for row in 0..25 {
            if row > 0 {
                screen.push_str("\r\n");
            }
            screen.push_str(&format!("line-{row:02}"));
        }
        engine.feed(screen.as_bytes());
        assert!(
            engine.scrollback() >= 2,
            "25 lines at 10 rows leave scrollback to scroll into"
        );
        assert!(
            engine.set_scroll(2),
            "scrolling back two rows moves the viewport"
        );

        let first = engine
            .read_edge(false)
            .expect("the first viewport row reads back");
        assert_eq!(first.text.trim_end(), "line-13", "first row two back");
        let last = engine
            .read_edge(true)
            .expect("the last viewport row reads back");
        assert_eq!(last.text.trim_end(), "line-22", "last row two back");

        engine.fetch_edges();
        let lead = engine.lead.as_ref().expect("fetch_edges reads a lead row");
        assert_eq!(lead.text.trim_end(), "line-12", "row above the viewport");
        let trail = engine
            .trail
            .as_ref()
            .expect("fetch_edges reads a trail row");
        assert_eq!(trail.text.trim_end(), "line-23", "row below the viewport");
        engine.kill();
    }

    /// Fractional-scrollback edge reads at a fullscreened grid, for before/after
    /// numbers. Run in release with `cargo test --release -p rune-tty
    /// perf_terminal_read_edge -- --ignored --nocapture` (debug timings are not
    /// comparable); reports measurements, not a timing threshold.
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_terminal_read_edge() {
        use std::hint::black_box;
        use std::time::Instant;

        let dir = std::env::temp_dir();
        let wake: Waker = Arc::new(|| {});
        let (cols, rows) = (200u16, 35u16);
        let mut engine =
            Engine::spawn(&dir, cols, rows, (8.0, 16.0), 2.0, crate::theme(true), wake)
                .expect("a shell on a pty");
        let body = "the quick brown fox jumps over the lazy dog compiling sheath v0.1.0 ";
        let mut screen = String::new();
        for row in 0..60 {
            let text: String = format!("{row:>4} {}", body.repeat(4))
                .chars()
                .take(cols as usize)
                .collect();
            screen.push_str(&text);
            screen.push_str("\r\n");
        }
        engine.feed(screen.as_bytes());
        engine.set_scroll(20);
        assert!(
            engine.scrollback() >= 20,
            "60 lines at {rows} rows leave scrollback to scroll into"
        );
        for _ in 0..5 {
            let warm = engine
                .read_edge(true)
                .expect("read_edge(true) reads a row back");
            assert!(!warm.text.is_empty(), "the last viewport row is not blank");
            black_box(warm);
            engine.fetch_edges();
        }
        let lead = engine.lead.as_ref().expect("fetch_edges reads a lead row");
        assert!(!lead.text.is_empty(), "the lead row is not blank");
        let trail = engine
            .trail
            .as_ref()
            .expect("fetch_edges reads a trail row");
        assert!(!trail.text.is_empty(), "the trail row is not blank");
        let mut edge = Vec::with_capacity(200);
        for _ in 0..200 {
            let at = Instant::now();
            let result = engine.read_edge(true);
            let elapsed = at.elapsed().as_secs_f64() * 1e3;
            black_box(result);
            edge.push(elapsed);
        }
        edge.sort_by(f64::total_cmp);
        println!(
            "read_edge(true) {cols}x{rows} scrolled 20: median {:.3} ms, p95 {:.3} ms",
            edge[edge.len() / 2],
            edge[(edge.len() as f64 * 0.95) as usize]
        );
        let mut edges = Vec::with_capacity(200);
        for _ in 0..200 {
            let at = Instant::now();
            engine.fetch_edges();
            edges.push(at.elapsed().as_secs_f64() * 1e3);
        }
        edges.sort_by(f64::total_cmp);
        println!(
            "fetch_edges {cols}x{rows} scrolled 20: median {:.3} ms, p95 {:.3} ms",
            edges[edges.len() / 2],
            edges[(edges.len() as f64 * 0.95) as usize]
        );
        engine.kill();
    }
}
