mod drain;
mod layout;
mod link;
mod metrics;
mod mouse;
mod protocol;
#[cfg(any(has_engine, test))]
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

const BLINK: Duration = Duration::from_millis(500);

const CLICK_INTERVAL: Duration = Duration::from_millis(400);

pub const MIN_HEIGHT: f32 = 120.0;
pub const MAX_HEIGHT: f32 = 720.0;
pub const DEFAULT_HEIGHT: f32 = 260.0;

/// How far a drag has to push past [`MIN_HEIGHT`] before the pane collapses. A resize that ends
/// at the minimum stops there; the margin is what tells a deliberate collapse from a drag that
/// just ran out of slope. It is half the minimum, so the dead band a drag has to cross either
/// way is always half the pane's smallest height.
pub const COLLAPSE_DRAG: f32 = MIN_HEIGHT / 2.0;

const LINE_HEIGHT: f32 = 16.5;

pub struct Terminal {
    open: bool,
    height: f32,
    pub frame: Frame,
    scroll: f32,
    pub focus: bool,
    last_press: Option<(Instant, (u16, u16), u8)>,
    blink_on: bool,
    blink_at: Instant,
    opened: bool,
    resizing: bool,
    last_resize: Option<Instant>,
    #[cfg(has_engine)]
    applied: Option<(u16, u16, f32, f32, f32)>,
    /// The screen's rect from its layout, which the grid size comes from.
    pub rect: [f32; 4],
    /// One cell, in points: the mono font's advance and line box, measured from the font.
    pub cell: f32,
    pub line: f32,
    scale: f32,
    fixed: bool,
    #[cfg(any(feature = "text-renderer", not(has_engine)))]
    tracking: f32,
    measured: Option<(rune::TextStyle, u32, u64, f32, f32, f32)>,
    pending: Option<PathBuf>,
    pub error: Option<String>,
    /// Why the pane has no terminal on this build.
    pub notice: Option<String>,
    fresh: bool,
    session: u64,
    copies: Vec<String>,
    search: Option<TextEdit>,
    /// The press that opened an OSC 8 link: the rest of its gesture is the link's, not a
    /// selection's.
    pub link_press: bool,
    hover_span: Option<link::LinkSpan>,
    hover_cell: Option<(u16, u16)>,
    #[cfg(all(has_engine, not(feature = "text-renderer")))]
    pub(crate) raster: std::cell::RefCell<Option<crate::raster::Cache>>,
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
            #[cfg(has_engine)]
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
            search: None,
            link_press: false,
            hover_span: None,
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

impl Terminal {
    pub fn new() -> Terminal {
        Terminal::default()
    }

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
        if !self.blinking() || now.saturating_duration_since(self.blink_at) < BLINK {
            self.blink_on = true;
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

    fn poll(&mut self, wake: Option<&Waker>, theme: Theme) -> bool {
        #[cfg(not(has_engine))]
        {
            let _ = (wake, theme);
            false
        }
        #[cfg(has_engine)]
        {
            if !self.open {
                if let Some(engine) = self.engine.as_mut() {
                    engine.drain();
                    if engine.shell_exited() {
                        self.engine = None;
                        self.session = self.session.wrapping_add(1);
                        self.fresh = true;
                    }
                }
                return false;
            }
            if let Some(dir) = self.pending.take() {
                self.start(dir, wake, theme);
            }
            let blinked = self.tick_blink(Instant::now());
            let (cols, rows) = self.grid_size();
            let Some(engine) = self.engine.as_mut() else {
                return blinked;
            };
            engine.set_theme(theme);
            let mut redraw = engine.drain();
            if engine.searching() && split(self.scroll).0 != engine.scroll_position() {
                self.scroll = engine.scroll_position() as f32;
                redraw = true;
            }
            redraw |= blinked;
            let want = (cols, rows, self.cell, self.line, self.scale);
            if self.applied != Some(want)
                && resize::resize_due(self.resizing, self.last_resize, Instant::now())
            {
                let changed = engine.resize(cols, rows, (self.cell, self.line), self.scale);
                self.applied = Some(want);
                if changed {
                    self.last_resize = Some(Instant::now());
                }
                redraw |= changed;
            }
            if engine.take_bell() {
                redraw = true;
            }
            if engine.holding() {
                return redraw;
            }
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
        Drain {
            redraw,
            copies: self.take_copies(),
            notifications: self.take_notifications(),
            exited: self.shell_exited(),
            blink: self.blink_wait(),
        }
    }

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

    /// Sends the key to the shell. Keys a terminal can't use are still consumed, so nothing
    /// behind the pane acts on them.
    pub fn key(&mut self, event: &KeyEvent) -> bool {
        self.blink_at = Instant::now();
        self.blink_on = true;
        let m = event.mods;
        if matches!(event.key, Key::Escape)
            && !(m.shift || m.cmd || m.ctrl || m.alt)
            && self.has_selection()
        {
            self.clear_selection();
            return true;
        }
        #[cfg(has_engine)]
        {
            let Some(engine) = self.engine.as_mut() else {
                return false;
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
    fn start(&mut self, dir: PathBuf, wake: Option<&Waker>, theme: Theme) {
        let Some(wake) = wake else {
            self.error = Some("The window is not ready for a terminal yet.".to_owned());
            return;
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
                self.session = self.session.wrapping_add(1);
                self.error = None;
                self.notice = None;
                self.fresh = true;
            }
            Err(err) => self.error = Some(err),
        }
    }
}
