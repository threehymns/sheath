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

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use buffers::Buffers;
use find::SEARCH_BUDGET;
use prompt::PromptMarks;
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

/// Wakes the app when a synchronized-output hold runs past [`HOLD_LIMIT`]: the terminal has no
/// clock of its own, so a silent hold would otherwise freeze the pane until the next event.
struct HoldTimer {
    deadline: Mutex<Option<Instant>>,
    signal: Condvar,
    stopped: AtomicBool,
}

impl HoldTimer {
    fn start(wake: Waker) -> Arc<HoldTimer> {
        let timer = Arc::new(HoldTimer {
            deadline: Mutex::new(None),
            signal: Condvar::new(),
            stopped: AtomicBool::new(false),
        });
        let worker = Arc::clone(&timer);
        std::thread::spawn(move || {
            let Ok(mut deadline) = worker.deadline.lock() else {
                return;
            };
            loop {
                if worker.stopped.load(Ordering::Acquire) {
                    return;
                }
                match *deadline {
                    Some(at) => {
                        let now = Instant::now();
                        if now >= at {
                            *deadline = None;
                            drop(deadline);
                            wake();
                            let Ok(guard) = worker.deadline.lock() else {
                                return;
                            };
                            deadline = guard;
                        } else {
                            let Ok((guard, _)) = worker.signal.wait_timeout(deadline, at - now)
                            else {
                                return;
                            };
                            deadline = guard;
                        }
                    }
                    None => {
                        let Ok(guard) = worker.signal.wait(deadline) else {
                            return;
                        };
                        deadline = guard;
                    }
                }
            }
        });
        timer
    }

    fn arm(&self, at: Instant) {
        if let Ok(mut deadline) = self.deadline.lock() {
            *deadline = Some(at);
            self.signal.notify_all();
        }
    }

    fn disarm(&self) {
        if let Ok(mut deadline) = self.deadline.lock() {
            *deadline = None;
            self.signal.notify_all();
        }
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.disarm();
    }
}

/// Clamps a requested grid and cell to the sizes the terminal and the shapes can draw in.
fn grid_metrics(cols: u16, rows: u16, cell: (f32, f32), scale: f32) -> (u16, u16, Metrics) {
    (
        cols.max(2),
        rows.max(1),
        Metrics {
            cell: cell.0.max(1.0),
            line: cell.1.max(1.0),
            scale: if scale > 0.0 { scale } else { 1.0 },
        },
    )
}

/// The cell box in whole device pixels, the unit the VT, the PTY and the mouse encoder count.
fn device_cell(metrics: Metrics) -> (u32, u32) {
    (
        (metrics.cell * metrics.scale).round().max(1.0) as u32,
        (metrics.line * metrics.scale).round().max(1.0) as u32,
    )
}

/// Applies the theme's default colours and light/dark answer to the terminal.
fn apply_theme(vt: &mut Vt, theme: Theme) {
    let _ = vt
        .set_default_fg_color(Some(theme.fg))
        .and_then(|vt| vt.set_default_bg_color(Some(theme.bg)))
        .and_then(|vt| vt.set_default_cursor_color(Some(theme.cursor)));
    // Programs ask which side of the theme they are drawing on (CSI ? 996 n) and pick their
    // own colours from the answer, as they do in Ghostty.
    vt.set_color_scheme(Some(parse::scheme(theme)));
}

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
    bell: bool,
    /// How many rows back from the bottom the viewport is drawn, as last told to libghostty.
    applied: usize,
    cols: u16,
    rows: u16,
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
    /// Wakes the app when [`hold`](Engine::hold) runs past [`HOLD_LIMIT`].
    hold_timer: Arc<HoldTimer>,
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
    /// Tracks OSC 133 prompt marks in the bytes being parsed, so a prompt cycle that starts and
    /// ends inside one parse batch still clears `input_since_prompt`.
    prompt_marks: PromptMarks,
    /// Whether input was written since that prompt began, through [`write`](Engine::write) or
    /// a key in `send_key`: a half-typed command the follow-up `cd` must not append itself to.
    input_since_prompt: bool,
    /// Bytes ever queued when that input was written, so a prompt cycle already queued before
    /// the input does not clear the guard.
    input_seq: u64,
    /// Whether the cursor line holds typed input cells, as last read off the screen.
    line_has_input: bool,
    /// The search over the screen and its history, while the pane's search field is open.
    find: Option<ghostty_vt::search::Search>,
    /// Whether that search has more of the scrollback to walk through.
    search_pending: bool,
    /// The kitty graphics placements, walked when a frame is read back.
    placements: Option<ghostty_vt::kitty::graphics::PlacementIterator>,
    /// Decoded pixels per placed image id, with the image generation they were read at.
    images: graphics::ImageCache,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.kill();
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
        let (cols, rows, metrics) = grid_metrics(cols, rows, cell, scale);
        let mut vt = Vt::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: MAX_SCROLLBACK,
        })
        .map_err(|err| err.to_string())?;
        apply_theme(&mut vt, theme);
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
        let (cell_px, line_px) = device_cell(metrics);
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

        let render = RenderState::new().map_err(|err| err.to_string())?;
        let keys = KeyEncoder::new().map_err(|err| err.to_string())?;
        let mouse = mouse::Encoder::new().map_err(|err| err.to_string())?;
        let key_event = EncoderEvent::new().map_err(|err| err.to_string())?;
        let buffers = Buffers::new().map_err(|err| err.to_string())?;
        let session = pty::spawn(dir, cols, rows, (cell_px, line_px), wake.clone())?;
        let hold_timer = HoldTimer::start(wake.clone());

        let history = vt.scrollback_rows().unwrap_or(0);
        let tracking = vt.is_mouse_tracking().unwrap_or(false);
        Ok(Engine {
            kind: session.kind,
            vt,
            render,
            keys,
            mouse,
            master: Some(session.master),
            writer: Some(session.writer),
            child: Some(session.child),
            incoming: session.incoming,
            parsed: 0,
            parse_time: Duration::ZERO,
            readback_time: Duration::ZERO,
            bell: false,
            applied: 0,
            cols,
            rows,
            metrics,
            title: String::new(),
            exited: false,
            anchor: None,
            clicks: 0,
            block: false,
            theme,
            scratch: String::new(),
            key_event,
            keybuf: Vec::new(),
            buffers,
            lead: None,
            trail: None,
            edges_at: None,
            force_full: true,
            defaults: None,
            history,
            tracking,
            keys_stale: true,
            pending: session.pending,
            wake,
            events: Vec::new(),
            clipboard: Vec::new(),
            progress: None,
            notes: Vec::new(),
            hold: None,
            hold_timer,
            // The shell starts in `dir`, so that is its folder until an OSC 7 says otherwise:
            // the header and a later "open here" follow from a known place, not a guess.
            pwd: Some(dir.to_path_buf()),
            reported: false,
            family: session.family,
            prompt_marked: false,
            prompt_marks: PromptMarks::default(),
            input_since_prompt: false,
            input_seq: 0,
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
            self.hold_timer.disarm();
            let _ = self.vt.set_mode(Mode::SYNC_OUTPUT, false);
            self.force_full = true;
            changed = true;
        }
        let at = Instant::now();
        let mut replies = std::mem::take(&mut self.buffers.replies);
        replies.clear();
        changed |= self.parse(&mut replies, at + PARSE_BUDGET);
        self.parse_time += at.elapsed();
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
            self.history = self.vt.scrollback_rows().unwrap_or(self.history);
            self.tracking = self.vt.is_mouse_tracking().unwrap_or(false);
            // The prompt mark moves with the bytes too (OSC 133): sampled here, between
            // chunks of output, so a command's C/D and the next prompt's A are each seen.
            self.sync_prompt();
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
        self.hold_timer.stop();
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
                let _ = child.wait();
            }
            drop(writer);
            drop(master);
        });
    }

    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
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

    /// Writes VT bytes into the parser, tracking OSC 133 prompt-cycle boundaries first so a
    /// complete command cycle in one batch still clears the input typed at the previous prompt.
    /// `base` is the stream index of `bytes[0]` when the bytes came from the PTY queue; a cycle
    /// that began before the latest input write belongs to the new prompt and must not clear
    /// that input's guard.
    fn write_vt(&mut self, bytes: &[u8], base: Option<u64>) {
        if let Some(start) = self.prompt_marks.scan(bytes, base.unwrap_or(0))
            && (base.is_none() || start >= self.input_seq)
        {
            self.input_since_prompt = false;
        }
        self.vt.vt_write(bytes);
    }

    /// Writes VT bytes straight into the parser, without the PTY, and applies what they raised
    /// the way the parse loop would. Tests use it to put an exact screen in front of the render
    /// path, and an exact clipboard, title or progress report in front of the app.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.write_vt(bytes, None);
        let mut replies = Vec::new();
        self.absorb_all(&mut replies);
        self.sync_prompt();
        // The parse loop refreshes the history count from the same place, and a test that scrolls
        // the viewport needs it to have moved with the bytes it fed.
        self.history = self.vt.scrollback_rows().unwrap_or(self.history);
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
            self.input_seq = self.incoming.pushed();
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
        apply_theme(&mut self.vt, theme);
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
        let path = other.display().to_string().replace('\\', "/");
        let uri = if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };
        engine.feed(format!("\x1b]7;{uri}\x07").as_bytes());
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

    /// A key the encoder has no glyph for is still consumed by the pane, so it never falls
    /// through to the handlers behind it.
    #[test]
    fn send_key_consumes_unmapped_keys() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        assert!(
            engine.send_key(&key(Key::Function(26))),
            "past F25 is still consumed"
        );
        engine.kill();
    }

    /// The public readiness predicate counts input typed since the prompt began, before its
    /// echo arrives, the same way `at_prompt` does.
    #[test]
    fn shell_input_ready_counts_input_since_the_prompt() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(
            engine.shell_input_ready(),
            "an empty marked prompt is ready"
        );
        assert!(engine.prompt_probe().ready, "and the probe agrees");
        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(!engine.shell_input_ready(), "typed input closes the gate");
        assert!(
            !engine.prompt_probe().ready,
            "and the probe's ready is false too"
        );
        engine.kill();
    }

    /// A command that finishes and returns its next prompt in one parse batch still starts a
    /// new prompt cycle, so input typed at the old prompt no longer closes the readiness gate.
    #[test]
    fn a_complete_prompt_cycle_in_one_batch_clears_input_since_the_prompt() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(
            engine.shell_input_ready(),
            "an empty marked prompt is ready"
        );
        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(!engine.shell_input_ready(), "typed input closes the gate");

        engine.feed(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(
            engine.shell_input_ready(),
            "the next empty prompt reopens the gate even in one batch"
        );
        assert!(engine.at_prompt(), "and at_prompt agrees");
        assert!(engine.prompt_probe().ready, "and the probe agrees");
        engine.kill();
    }

    /// A repeated prompt mark while the cursor is already marked (a redraw) does not clear
    /// input typed at that prompt whose echo has not arrived yet.
    #[test]
    fn a_repeated_prompt_mark_keeps_input_since_the_prompt() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(!engine.shell_input_ready(), "typed input closes the gate");

        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(
            !engine.shell_input_ready(),
            "a redrawn prompt mark keeps the typed input marked"
        );
        engine.kill();
    }

    /// A UTF-8 continuation byte is text, not a C1 OSC introducer, even when the sequence is
    /// split across chunks: the VT parser decodes `Ý` and sees no command-start mark, so a
    /// later prompt redraw must not clear the pending input guard.
    #[test]
    fn a_utf8_continuation_byte_does_not_start_an_osc() {
        let dir = std::env::temp_dir();
        for chunks in [
            &[b"\xc3\x9d133;C\x07\r\x1b[2K\x1b]133;A\x07$ \x1b]133;B\x07".as_slice()][..],
            &[
                b"\xc3".as_slice(),
                b"\x9d133;C\x07\r\x1b[2K\x1b]133;A\x07$ \x1b]133;B\x07".as_slice(),
            ][..],
        ] {
            let mut engine = spawned(&dir);
            engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
            assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
            assert!(!engine.shell_input_ready(), "typed input closes the gate");
            for chunk in chunks {
                engine.feed(chunk);
            }
            assert!(
                engine.input_since_prompt,
                "a UTF-8 continuation byte is not an OSC introducer"
            );
            assert!(!engine.shell_input_ready());
            engine.kill();
        }
    }

    /// Input typed at the new prompt after its C/D/A cycle was already queued must keep its
    /// guard when that older cycle is parsed, so a follow-up `cd` cannot append to it.
    #[test]
    fn input_typed_after_a_queued_prompt_cycle_stays_guarded() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.shell_input_ready());
        engine
            .incoming
            .push(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(!engine.shell_input_ready(), "typed input closes the gate");
        engine.drain();
        assert!(
            engine.input_since_prompt,
            "a cycle queued before the input does not clear its guard"
        );
        assert!(!engine.shell_input_ready());
        assert!(!engine.at_prompt(), "at_prompt agrees");
        engine.kill();
    }

    /// Input typed before the next cycle was queued still clears when that cycle is parsed.
    #[test]
    fn input_typed_before_a_queued_prompt_cycle_is_cleared() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        engine.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert!(engine.send_key(&key(Key::Text("x".to_owned()))));
        assert!(!engine.shell_input_ready(), "typed input closes the gate");
        engine
            .incoming
            .push(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
        engine.drain();
        assert!(
            !engine.input_since_prompt,
            "a cycle queued after the input clears the guard"
        );
        assert!(engine.prompt_marked, "the new prompt is marked");
        engine.kill();
    }

    /// Windows drive URIs arrive as `file:///C:/...` or `file://C:/...`, and the drive is the
    /// root of the path rather than a host or a directory under `/`. On Unix the leading slash
    /// before a drive-like segment is part of an absolute path.
    #[test]
    fn windows_drive_file_uris_decode_to_the_drive_path() {
        #[cfg(windows)]
        for uri in [
            "file:///C:/Users/me",
            "file://C:/Users/me",
            "file://localhost/C:/Users/me",
        ] {
            assert_eq!(
                directory(uri).as_deref(),
                Some(Path::new("C:/Users/me")),
                "{uri}"
            );
        }
        #[cfg(not(windows))]
        {
            for uri in ["file:///C:/Users/me", "file://localhost/C:/Users/me"] {
                assert_eq!(
                    directory(uri).as_deref(),
                    Some(Path::new("/C:/Users/me")),
                    "{uri}"
                );
            }
            assert_eq!(
                directory("file://C:/Users/me").as_deref(),
                Some(Path::new("C:/Users/me")),
                "a drive URI without a leading slash still names the drive path"
            );
        }
    }

    /// The hold timer wakes the app once its deadline passes, not before.
    #[test]
    fn hold_timer_wakes_at_its_deadline() {
        use std::sync::atomic::AtomicUsize;

        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake: Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let timer = HoldTimer::start(wake);
        let at = Instant::now() + Duration::from_millis(50);
        timer.arm(at);
        let deadline = Instant::now() + Duration::from_secs(2);
        while wakes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(wakes.load(Ordering::SeqCst) > 0, "the timer woke the app");
        assert!(Instant::now() >= at, "not before the deadline");
        timer.stop();
    }

    /// A silent synchronized-output hold is released after its limit and asks for the frame
    /// that shows the screen, even though no more bytes arrive. The timer's wake is counted on
    /// its own callback, so PTY reader wakes from the shell cannot satisfy the assertion.
    #[test]
    fn a_silent_hold_wakes_the_pane_when_its_limit_passes() {
        use std::sync::atomic::AtomicUsize;

        let dir = std::env::temp_dir();
        let timer_wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&timer_wakes);
        let timer_wake: Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let mut engine = Engine::spawn(
            &dir,
            40,
            10,
            (8.0, 16.0),
            2.0,
            crate::theme(true),
            Arc::new(|| {}),
        )
        .expect("a shell on a pty");
        engine.hold_timer.stop();
        engine.hold_timer = HoldTimer::start(timer_wake);
        engine.feed(b"\x1b[?2026h");
        assert!(engine.holding(), "the program holds the screen");
        let started = engine.hold.expect("the hold started");
        let deadline = started + HOLD_LIMIT + Duration::from_millis(50);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            timer_wakes.load(Ordering::SeqCst) > 0,
            "the hold timeout asked for a frame"
        );
        assert!(engine.drain(), "the drain releases the expired hold");
        assert!(!engine.holding(), "the hold is over");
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

    /// A search puts the selected match at the top of the viewport, not at its bottom.
    #[test]
    fn search_scrolls_the_match_to_the_top_of_the_viewport() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        let mut screen = String::from("\x1b[2J\x1b[H");
        for row in 0..25 {
            if row > 0 {
                screen.push_str("\r\n");
            }
            if row == 5 {
                screen.push_str("needle here");
            } else {
                screen.push_str(&format!("line-{row:02}"));
            }
        }
        engine.feed(screen.as_bytes());
        assert!(engine.search("needle"));
        engine.search_step(Duration::from_secs(5));
        assert_eq!(
            engine.scroll_position(),
            10,
            "a match at screen row 5 sits at the top of a 10-row viewport"
        );
        let frame = engine.frame();
        assert!(
            frame.lines[0].text.contains("needle"),
            "the match is on the first row"
        );
        engine.end_search();
        engine.kill();
    }

    /// At the top of the scrollback there is no row above the viewport, and reading the edges
    /// must leave the viewport at the top rather than one row below it.
    #[test]
    fn fetch_edges_at_the_top_of_scrollback_keeps_the_viewport_there() {
        let dir = std::env::temp_dir();
        let mut engine = spawned(&dir);
        let mut screen = String::from("\x1b[2J\x1b[H");
        for row in 0..25 {
            if row > 0 {
                screen.push_str("\r\n");
            }
            screen.push_str(&format!("line-{row:02}"));
        }
        engine.feed(screen.as_bytes());
        let top = engine.scrollback();
        assert!(top >= 2, "25 lines at 10 rows leave scrollback");
        assert!(engine.set_scroll(top), "scroll to the top");
        let first = engine.read_edge(false).expect("top row reads back");
        assert_eq!(first.text.trim_end(), "line-00");
        engine.fetch_edges();
        assert!(
            engine.lead.is_none(),
            "nothing sits above the top of scrollback"
        );
        let trail = engine
            .trail
            .as_ref()
            .expect("the row below the viewport is read");
        assert_eq!(
            trail.text.trim_end(),
            "line-10",
            "row below the 10-row viewport at top"
        );
        let still = engine.read_edge(false).expect("top row still reads back");
        assert_eq!(
            still.text.trim_end(),
            "line-00",
            "the viewport stayed at the top"
        );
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
