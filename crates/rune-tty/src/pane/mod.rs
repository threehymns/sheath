//! The terminal pane's state: whether it shows, how tall it is, the last frame, and the
//! fractional scroll that makes the wheel smooth. The engine behind it is native only; the web
//! build keeps this type so the app compiles and the pane can say where the terminal lives.

mod drain;
mod layout;
mod link;
mod metrics;
mod mouse;
mod protocol;
mod resize;
mod scroll;
mod search;
mod select;

pub use drain::Drain;
pub(crate) use mouse::MouseAction;
pub use scroll::split;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::{Key, KeyEvent, TextEdit, Waker};

use crate::Theme;
#[cfg(has_engine)]
use crate::engine::Engine;
use crate::grid::Frame;

/// How long each half of the cursor's blink lasts, the rate xterm and Ghostty blink at. Only a
/// cursor the program asked to blink blinks, so a plain shell costs no frames at all.
const BLINK: Duration = Duration::from_millis(500);

/// How soon a second press on the same cell counts as a double click. Ghostty reads the
/// platform's own interval; the pane has no such answer, so this is the common one.
const CLICK_INTERVAL: Duration = Duration::from_millis(400);

pub const MIN_HEIGHT: f32 = 120.0;
pub const MAX_HEIGHT: f32 = 720.0;
pub const DEFAULT_HEIGHT: f32 = 260.0;

/// How far a drag has to push past [`MIN_HEIGHT`] before the pane collapses. A resize that ends
/// at the minimum stops there; the margin is what tells a deliberate collapse from a drag that
/// just ran out of slope. It is half the minimum, so the dead band a drag has to cross either
/// way is always half the pane's smallest height.
pub const COLLAPSE_DRAG: f32 = MIN_HEIGHT / 2.0;

/// A row's height before the mono font has been measured (see [`Terminal::measure`]): the font's
/// own line box replaces it on the first frame.
const LINE_HEIGHT: f32 = 16.5;

pub struct Terminal {
    open: bool,
    height: f32,
    pub frame: Frame,
    scroll: f32,
    pub focus: bool,
    /// The last press the grid saw: when, on which cell, and how many in a row it was. A press
    /// on the same cell soon after is the double click that selects a word, and a third the
    /// line.
    last_press: Option<(Instant, (u16, u16), u8)>,
    /// Whether the cursor is in its drawn half of the blink, and when the half started.
    blink_on: bool,
    blink_at: Instant,
    /// Whether the drag in flight has shown the pane. A gesture that did is a resize, so its
    /// release is not the click that opens a collapsed pane.
    opened: bool,
    /// A resize drag is in flight (see `resize.rs`): while it is, the poll applies a new
    /// grid size to the engine at most once per `RESIZE_COALESCE` instead of per move.
    resizing: bool,
    /// When the engine last took a new grid size, and the size and cell metrics it took:
    /// the throttle's state, and the record of what a poll can skip re-asking for.
    last_resize: Option<Instant>,
    #[cfg_attr(not(has_engine), allow(dead_code))]
    applied: Option<(u16, u16, f32, f32, f32)>,
    /// The screen's rect from its layout, which the grid size comes from.
    pub rect: [f32; 4],
    /// One cell, in points: the mono font's advance and line box, measured from the font.
    pub cell: f32,
    pub line: f32,
    /// Device pixels per point, as the font was measured: a cell-filling character's rule is one
    /// device pixel wide however much the display is scaled.
    scale: f32,
    /// Whether the cell is given (a prepared frame in a test) instead of measured from the font.
    fixed: bool,
    /// Extra space per glyph: the shaper's advance plus this is exactly one cell.
    #[cfg(any(feature = "text-renderer", not(has_engine)))]
    tracking: f32,
    /// The last measure that landed, as (natural style, scale bits, font epoch, cell, line,
    /// tracking): a poll re-measures over the same inputs every frame, so an unchanged triple
    /// reuses the cell instead of shaping "M" again, and a new style, scale or font epoch
    /// re-measures. The style carries the font family, and the epoch everything underneath it.
    measured: Option<(rune::TextStyle, u32, u64, f32, f32, f32)>,
    /// The folder the shell starts in, waiting for the first poll to start it.
    pending: Option<PathBuf>,
    pub error: Option<String>,
    /// Why the pane has no terminal on this build.
    pub notice: Option<String>,
    fresh: bool,
    /// Which shell session this pane holds, bumped whenever the engine is ended or replaced:
    /// a clipboard read that began in an earlier session must not paste into the new one.
    session: u64,
    copies: Vec<String>,
    /// Notifications the shell sent, kept when a collapsed shell exits so the final ones reach
    /// the next drain after the engine is gone.
    notes: Vec<(String, String)>,
    /// Whether a collapsed shell exited since the last drain, so the exit is still reported
    /// after the engine is dropped.
    ended: bool,
    /// Bounds the final drain after the shell exits when a background child keeps writing.
    #[cfg(has_engine)]
    exit_drain: layout::ExitDrain,
    /// The search field, while the pane is searching its scrollback.
    search: Option<TextEdit>,
    /// The press that opened an OSC 8 link: the rest of its gesture is the link's, not a
    /// selection's.
    pub link_press: bool,
    /// The link the pointer is over, as its row and the columns it covers, and the cell that
    /// answer was read for: a move inside that cell never reaches the engine.
    hover: Option<(u16, u16, u16)>,
    hover_cell: Option<(u16, u16)>,
    /// The grid's streamed image and the rows it was painted from. The cache diffs each frame
    /// against the last one it painted, so it belongs to this terminal: a window with two panes
    /// streams two images, one per shell, rather than one image they take turns writing.
    #[cfg(all(has_engine, not(feature = "text-renderer")))]
    pub(crate) raster: std::cell::RefCell<Option<crate::raster::Cache>>,
    /// The text renderer's built rows and the lines they were built from, so a view build
    /// over an unchanged frame reuses them instead of rebuilding every row element.
    #[cfg(any(feature = "text-renderer", not(has_engine)))]
    pub(crate) text_rows: std::cell::RefCell<crate::rows::RowCache>,
    #[cfg(has_engine)]
    engine: Option<Engine>,
}

impl Default for Terminal {
    fn default() -> Self {
        Terminal {
            open: false,
            height: DEFAULT_HEIGHT,
            frame: Frame::default(),
            scroll: 0.0,
            focus: false,
            last_press: None,
            blink_on: true,
            blink_at: Instant::now(),
            opened: false,
            resizing: false,
            last_resize: None,
            applied: None,
            rect: [0.0; 4],
            cell: 7.6,
            line: LINE_HEIGHT,
            scale: 1.0,
            fixed: false,
            #[cfg(any(feature = "text-renderer", not(has_engine)))]
            tracking: 0.0,
            measured: None,
            pending: None,
            error: None,
            notice: None,
            fresh: false,
            session: 0,
            copies: Vec::new(),
            notes: Vec::new(),
            ended: false,
            #[cfg(has_engine)]
            exit_drain: layout::ExitDrain::default(),
            search: None,
            link_press: false,
            hover: None,
            hover_cell: None,
            #[cfg(all(has_engine, not(feature = "text-renderer")))]
            raster: std::cell::RefCell::new(None),
            #[cfg(any(feature = "text-renderer", not(has_engine)))]
            text_rows: std::cell::RefCell::new(crate::rows::RowCache::default()),
            #[cfg(has_engine)]
            engine: None,
        }
    }
}

// The pane's state is built on both targets; only the native build has an engine behind it, so
// the web build's copy has fields and methods nothing reads.
#[cfg_attr(not(has_engine), allow(dead_code))]
impl Terminal {
    pub fn new() -> Terminal {
        Terminal::default()
    }

    /// Whether the cursor blinks at all: the program asked for a blinking cursor, the pane is
    /// open, and the keyboard is here, which is where the cursor is what the user is looking at.
    /// Everything else keeps it solid, so an idle pane never asks for a frame.
    fn blinking(&self) -> bool {
        self.open && self.focus && self.frame.cursor_blink
    }

    /// Whether to draw the cursor this frame: solid unless it is blinking and in its off half.
    pub fn cursor_on(&self) -> bool {
        self.blink_on || !self.blinking()
    }

    /// Advances the blink: flips the phase once a half is up and says so, which is the one thing
    /// a view build needs. The frame is not rebuilt, since only the cursor's own wash changes.
    pub fn tick_blink(&mut self, now: Instant) -> bool {
        if !self.blinking() {
            self.blink_on = true;
            return false;
        }
        if now.saturating_duration_since(self.blink_at) < BLINK {
            return false;
        }
        self.blink_at = now;
        self.blink_on = !self.blink_on;
        true
    }

    /// How long until the next blink phase, for the frame loop to come back for it. `None` when
    /// the cursor is solid, so a pane nobody is typing in costs no frames.
    pub fn blink_wait(&self) -> Option<Duration> {
        self.blinking()
            .then(|| BLINK.saturating_sub(Instant::now().saturating_duration_since(self.blink_at)))
    }

    /// Whether the rows the view draws are behind what the pane holds: a selection, a search or
    /// a clear changed them without the shell writing a byte. A poll clears it by rebuilding the
    /// frame, and nothing in the shell's output asks for that frame, so a window whose key
    /// handler changed the rows asks its loop for the next one itself.
    pub fn frame_stale(&self) -> bool {
        self.fresh
    }

    /// Reads the PTY, resizes the grid to the rect it was laid out in, and rebuilds the frame
    /// when anything moved.
    fn poll(&mut self, wake: Option<&Waker>, theme: Theme) -> bool {
        #[cfg(not(has_engine))]
        {
            let _ = (wake, theme);
            false
        }
        #[cfg(has_engine)]
        {
            if !self.open {
                // A collapsed pane still notices its shell ending, so opening it again starts a
                // fresh shell instead of showing one that already exited. Its final clipboard
                // and notifications are kept for the drain that reports the exit.
                let mut changed = false;
                if let Some(engine) = self.engine.as_mut() {
                    engine.drain();
                    if self.exit_drain.ready(
                        engine.shell_exited(),
                        engine.stats().queued,
                        Instant::now(),
                    ) {
                        self.exit_drain.reset();
                        self.copies.extend(engine.take_clipboard());
                        self.notes.extend(engine.take_notifications());
                        self.engine = None;
                        self.session = self.session.wrapping_add(1);
                        self.frame = Frame::default();
                        self.scroll = 0.0;
                        self.fresh = true;
                        self.search = None;
                        self.applied = None;
                        self.ended = true;
                        changed = true;
                    }
                }
                return changed;
            }
            let error_before = self.error.clone();
            if let Some(dir) = self.pending.take()
                && let Err(dir) = self.start(dir, wake, theme)
            {
                self.pending = Some(dir);
            }
            let error_changed = self.error != error_before;
            // The cursor's half flips before the engine is borrowed: the view draws the cursor,
            // so the frame is built again but the grid is not read for it.
            let blinked = self.tick_blink(Instant::now());
            let (cols, rows) = self.grid_size();
            let Some(engine) = self.engine.as_mut() else {
                return blinked || error_changed;
            };
            // A switch between light and dark while the shell runs belongs on the screen too,
            // not just on the next shell that starts.
            engine.set_theme(theme);
            let mut redraw = engine.drain();
            // A search scrolls the viewport from the engine's side; the pane's fractional
            // scroll follows it so the rows drawn are the rows the match is on. Only a moved
            // viewport asks for a frame here: a search step that ran already set `redraw`
            // through the drain, and an idle poll while the field is open has nothing new to
            // draw, so it must not rebuild the frame (and read the screen back) every frame.
            if engine.searching() && split(self.scroll).0 != engine.scroll_position() {
                self.scroll = engine.scroll_position() as f32;
                redraw = true;
            }
            redraw |= blinked;
            redraw |= error_changed;
            // A resize drag applies its size at most once per interval (see `resize.rs`);
            // the want is recomputed from the rect each poll, so a deferred size needs
            // no storing — the latest one applies when the interval passes or it ends.
            let want = (cols, rows, self.cell, self.line, self.scale);
            if self.applied != Some(want)
                && resize::resize_due(self.resizing, self.last_resize, Instant::now())
            {
                let changed = engine.resize(cols, rows, (self.cell, self.line), self.scale);
                // Unchanged means the engine already is this size (clamped), so
                // recording the want spares the repeat call either way.
                self.applied = Some(want);
                if changed {
                    self.last_resize = Some(Instant::now());
                }
                redraw |= changed;
            }
            if engine.take_bell() {
                redraw = true;
            }
            // A program in a synchronized-output hold (mode 2026) is still assembling its frame: drawing
            // now would show the half-written screen the hold exists to hide. The bytes keep being
            // parsed, and the frame is drawn the moment the hold ends.
            if engine.holding() {
                return redraw;
            }
            // A stale frame is a change the shell knows nothing about: a selection, a copy or a
            // search moved the rows without a byte arriving, so the app has to be told to draw
            // them. `refresh` takes the flag, so it is read first.
            let stale = self.fresh;
            if redraw || stale || split(self.scroll).1 > 0.0 {
                self.refresh();
            }
            if redraw {
                self.clamp_scroll();
            }
            redraw |= stale;
            redraw
        }
    }

    /// Reads the PTY and hands back everything one frame's poll produced: the redraw, the
    /// clipboard and notifications the shell sent, whether its shell ended, and the next blink.
    /// The app and the standalone window aggregate this instead of repeating the sequence of
    /// `poll`, `take_copies`, `take_notifications`, `shell_exited` and `blink_wait`.
    pub fn drain(&mut self, wake: Option<&Waker>, theme: Theme) -> Drain {
        let redraw = self.poll(wake, theme);
        let exited = self.shell_exited();
        self.ended = false;
        #[cfg(has_engine)]
        let notifications = {
            let mut out = std::mem::take(&mut self.notes);
            if let Some(engine) = self.engine.as_mut() {
                out.extend(engine.take_notifications());
            }
            out
        };
        #[cfg(not(has_engine))]
        let notifications = std::mem::take(&mut self.notes);
        Drain {
            redraw,
            copies: self.take_copies(),
            notifications,
            exited,
            blink: self.blink_wait(),
        }
    }

    /// Reads the viewport into the frame at the scroll the pane is showing. The view is built
    /// from this frame, so a wheel refreshes here as well as in the poll: a scroll that lands
    /// between the two would otherwise draw the new offset over the previous row set, which
    /// shows as the content jumping back a row at every boundary it crosses.
    fn refresh(&mut self) {
        let fraction = split(self.scroll).1 > 0.0;
        #[cfg(has_engine)]
        if let Some(engine) = self.engine.as_mut() {
            engine.ensure_edges(fraction);
            engine.fill(&mut self.frame);
        }
        #[cfg(not(has_engine))]
        let _ = fraction;
        self.fresh = false;
    }

    /// Sends the key to the shell. Says whether the shell took it: a key the terminal cannot
    /// encode is declined, so the caller can let it fall through.
    pub fn key(&mut self, event: &KeyEvent) -> bool {
        // The cursor is solid while the user types: chasing a blink in the middle of a keystroke
        // is what makes a blinking cursor feel like it lags the keyboard.
        self.blink_at = Instant::now();
        self.blink_on = true;
        // Escape dismisses a link-open error or ends a selection before the shell sees it: both
        // are the pane's own state, so the key dismisses them the way it dismisses a dialog, and
        // a shell that got it would read a cancel nobody typed at it. Modifiers keep their
        // meaning and go straight to the shell.
        let m = event.mods;
        if matches!(event.key, Key::Escape) && !(m.shift || m.cmd || m.ctrl || m.alt) {
            if self.error.is_some() && !self.frame.lines.is_empty() {
                self.error = None;
                return true;
            }
            if self.has_selection() {
                self.clear_selection();
                return true;
            }
        }
        #[cfg(has_engine)]
        {
            let Some(engine) = self.engine.as_mut() else {
                // An open, focused pane without an engine (a shell that has not spawned or
                // failed to start) still owns the keyboard its caller offered it: declining
                // here would let Backspace fall through to the file list behind the pane.
                return self.open && self.focus;
            };
            let consumed = engine.send_key(event);
            if consumed {
                self.scroll_to_bottom();
            }
            consumed
        }
        #[cfg(not(has_engine))]
        {
            let _ = event;
            // The stub still owns the keyboard while it is open and focused (the caller
            // checks the pane's own exit chords before offering the key): declining here
            // would let the key fall through to whatever sits behind the pane, Backspace
            // included, and act there instead.
            self.open && self.focus
        }
    }

    pub fn paste(&mut self, text: &str) {
        #[cfg(has_engine)]
        if let Some(engine) = self.engine.as_mut() {
            engine.paste(text);
            self.scroll_to_bottom();
        }
        #[cfg(not(has_engine))]
        let _ = text;
    }

    /// The generation of the shell session now behind the pane.
    pub fn session_generation(&self) -> u64 {
        self.session
    }

    /// Pastes `text` only when the pane still holds the session it was read for: a read that
    /// outlived its shell (closed and reopened while it was in flight) is discarded instead
    /// of landing in the replacement shell.
    pub fn paste_for_session(&mut self, text: &str, session: u64) {
        if self.session == session {
            self.paste(text);
        }
    }

    /// Shows a prepared frame without a shell, so a benchmark can time the pane's own view.
    pub fn show_for_test(&mut self, frame: Frame) {
        self.open = true;
        self.focus = true;
        self.frame = frame;
        self.cell = 8.0;
        self.line = 16.0;
        #[cfg(any(feature = "text-renderer", not(has_engine)))]
        {
            self.tracking = 0.0;
        }
        // A prepared frame comes with prepared geometry; the live pane measures the font.
        self.fixed = true;
        self.rect = [0.0, 0.0, 1160.0, 224.0];
    }

    /// What the pane is behind by: bytes queued, the oldest one's wait, and bytes parsed.
    #[cfg(has_engine)]
    pub fn stats(&self) -> Option<crate::engine::Stats> {
        self.engine.as_ref().map(|engine| engine.stats())
    }

    /// Gives the keyboard to the shell, or takes it away, telling a program that asked for
    /// focus reports (mode 1004) either way.
    pub fn set_focus(&mut self, focus: bool) {
        if self.focus == focus {
            return;
        }
        self.focus = focus;
        #[cfg(has_engine)]
        if let Some(engine) = self.engine.as_mut() {
            engine.report_focus(focus);
        }
    }

    #[cfg(has_engine)]
    fn start(&mut self, dir: PathBuf, wake: Option<&Waker>, theme: Theme) -> Result<(), PathBuf> {
        let Some(wake) = wake else {
            self.error = Some("The window is not ready for a terminal yet.".to_owned());
            return Err(dir);
        };
        let (cols, rows) = self.grid_size();
        match Engine::spawn(
            &dir,
            cols,
            rows,
            (self.cell, self.line),
            self.scale,
            theme,
            wake.clone(),
        ) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.exit_drain.reset();
                self.session = self.session.wrapping_add(1);
                self.error = None;
                self.notice = None;
                self.fresh = true;
                self.ended = false;
                Ok(())
            }
            Err(err) => {
                self.error = Some(err);
                Err(dir)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blink_off_half_stays_off_until_the_next_half() {
        let mut term = Terminal::new();
        term.open = true;
        term.focus = true;
        term.frame.cursor_blink = true;
        let start = Instant::now();
        term.blink_at = start;
        term.blink_on = true;
        assert!(term.tick_blink(start + BLINK));
        assert!(!term.cursor_on());
        assert!(!term.tick_blink(start + BLINK + BLINK / 2));
        assert!(!term.cursor_on(), "the off half stays off");
        assert!(term.tick_blink(start + BLINK * 2));
        assert!(term.cursor_on());
    }
}
