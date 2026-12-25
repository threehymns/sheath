//! Avar: a window that is only the terminal. The same crate, rows and scroll as the pane inside
//! Sheath, with none of the file manager around it — a shell, a full-window grid, and the wheel
//! and drag that go with it. On top of it: tabs, each its own layout of blocks, every block its
//! own shell — split right or down as often as you like, zoom one into the tab, resize or even
//! out the splits, and give any of them the keyboard — plus the shared command palette, a keybind
//! editor, and the `keybinds.kdl`
//! those overrides live in. The tabs and the splits are rune-kit's own shell pieces: a `Sidebar`
//! whose rows drag to reorder, and a `SplitView` around the tab on screen.
//!
//! ```sh
//! cargo run -p avar            # a shell in the folder you are in
//! cargo run -p avar -- ~/src   # ... or in another one
//! ```

mod action;
mod commands;
mod config;
mod frame;
mod icons;
mod motion;
mod panes;
#[cfg(test)]
mod perf;
mod settings;
mod tabs;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use action::{Action, routed_action};
use actions::{Keybinds, Outcome, Recorder, default_shortcut};
use actions_ui::{KeybindHost, Palette, PaletteHost};
use motion::{TabDirection, TabTiming, TabTransition};
use rune::{Key, KeyEvent, PhysicalInput, Shortcut, ShortcutError, Tx, WakeKey, Waker};

/// The blink timer's replaceable wake token: re-asking each poll replaces the one
/// pending entry instead of stacking one per frame.
const BLINK_WAKE: WakeKey = WakeKey::new(1);
use rune_kit::shell::PaneState;
use rune_theme_opencode as theme;
use settings::{Pick, SettingsTab};
use tabs::Tabs;

/// Where the shell starts: the first path on the command line that is a folder, else the folder
/// the window was started in.
fn start_dir() -> PathBuf {
    std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub struct Window {
    /// The tabs, their shells and which of them has the keyboard.
    tabs: Tabs,
    /// The tab rail's own width, which hides like the app's sidebar.
    rail: PaneState,
    /// Whether the rail was open when its grip drag started, so a cancel restores it.
    rail_drag_open: bool,
    /// The appearance the last frame drew in, so the shell starts in the colours on screen.
    dark: Cell<bool>,
    /// The device scale: a terminal's cell is a whole number of its pixels.
    scale: Cell<f32>,
    /// The window's waker, which the terminal's reader thread holds to ask for a frame.
    wake: Option<Waker>,
    /// The open command bar's field and selection; dropped when the bar closes.
    palette: Option<Palette>,
    /// The chords, the recorders the editor edits them through, and the file behind both.
    keybinds: Keybinds<Action>,
    recorders: BTreeMap<Action, Recorder>,
    store: config::Store,
    /// The settings beside them, and the tab layout they currently ask for.
    prefs: config::Store,
    horizontal: bool,
    /// Whether each pane draws its header above its shell.
    headers: bool,
    /// Whether the window draws its own slim top bar above the panes.
    top_bar: bool,
    /// How a tab gives way to the next one, the spring that transition runs on, and which edge
    /// a slide comes in from.
    tab_transition: TabTransition,
    tab_timing: TabTiming,
    tab_direction: TabDirection,
    /// The settings window, with the tab it was left on, while it is up.
    settings: Option<SettingsTab>,
    /// The appearance page's open dropdown, if one is.
    pick: Option<Pick>,
    /// Whether `AVAR_TERM_STATS` was set when the window started, read once there: checking
    /// the environment on every poll would cost more than the idle frames it gates, and a
    /// diagnostic variable set mid-session taking effect is not worth that.
    stats_on: bool,
    /// Frames drawn since the last report, the bytes parsed by then, and when that report was
    /// due. `AVAR_TERM_STATS=1` prints them once a second: the frame rate the window really
    /// drew, how far behind the shell it is, and how much is still queued.
    frames: u64,
    parsed: u64,
    parse: Duration,
    readback: Duration,
    built: Cell<Duration>,
    logged: Instant,
    /// The tab and block the stats baselines were read from, so a focus change starts a fresh
    /// interval instead of subtracting another terminal's totals.
    stats_term: Option<(u64, u64)>,
}

impl Window {
    /// Asks for the frame a pane change needs when the shell will not: a selection that came or
    /// went is drawn by the next frame, not by anything the shell writes.
    fn wake_frame(&self, tx: &mut Tx) {
        if self.tabs.focused().is_some_and(|term| term.frame_stale()) {
            tx.wake_after(Duration::ZERO);
        }
    }

    pub fn start() -> Window {
        let store = config::Store::open(config::KEYBINDS);
        let keybinds = actions_kdl::keybinds::read::<Action>(store.doc());
        let prefs = config::Store::open(config::SETTINGS);
        let horizontal = prefs
            .setting(config::Setting::HorizontalTabs)
            .unwrap_or_else(|| config::Setting::HorizontalTabs.default_on());
        let headers = prefs
            .setting(config::Setting::PaneHeaders)
            .unwrap_or_else(|| config::Setting::PaneHeaders.default_on());
        let top_bar = prefs
            .setting(config::Setting::TopBar)
            .unwrap_or_else(|| config::Setting::TopBar.default_on());
        let tab_transition = prefs
            .choice(config::TAB_TRANSITION)
            .and_then(|name| TabTransition::from_name(&name))
            .unwrap_or_default();
        let tab_timing = prefs
            .choice(config::TAB_TIMING)
            .and_then(|name| TabTiming::from_name(&name))
            .unwrap_or_default();
        let tab_direction = prefs
            .choice(config::TAB_DIRECTION)
            .and_then(|name| TabDirection::from_name(&name))
            .unwrap_or_default();
        Window {
            tabs: Tabs::new(start_dir()),
            rail: PaneState::new(tabs::RAIL).range(tabs::RAIL_MIN, tabs::RAIL_MAX),
            rail_drag_open: true,
            dark: Cell::new(true),
            scale: Cell::new(1.0),
            wake: None,
            palette: None,
            keybinds,
            recorders: Keybinds::<Action>::recorders(),
            store,
            prefs,
            horizontal,
            headers,
            top_bar,
            tab_transition,
            tab_timing,
            tab_direction,
            settings: None,
            pick: None,
            stats_on: std::env::var_os("AVAR_TERM_STATS").is_some(),
            frames: 0,
            parsed: 0,
            parse: Duration::ZERO,
            readback: Duration::ZERO,
            built: Cell::new(Duration::ZERO),
            logged: Instant::now(),
            stats_term: None,
        }
    }

    /// Whether the tabs are drawn as a bar across the top instead of the rail down the side.
    pub(crate) fn horizontal_tabs(&self) -> bool {
        self.horizontal
    }

    /// Puts the tabs along the top, or back in the rail, and writes the choice down so the next
    /// window opens the same way.
    pub(crate) fn set_horizontal_tabs(&mut self, on: bool) {
        self.horizontal = on;
        self.prefs.set_setting(config::Setting::HorizontalTabs, on);
    }

    /// Whether each pane draws its header above its shell.
    pub(crate) fn pane_headers(&self) -> bool {
        self.headers
    }

    /// Shows the pane headers, or takes them away, and writes the choice down so the next window
    /// opens the same way.
    pub(crate) fn set_pane_headers(&mut self, on: bool) {
        self.headers = on;
        self.prefs.set_setting(config::Setting::PaneHeaders, on);
    }

    /// Whether the window draws its own slim top bar above the panes.
    pub(crate) fn top_bar(&self) -> bool {
        self.top_bar
    }

    /// The settings file's last problem, for the appearance page to show as the shortcuts
    /// page shows the keybinds file's: a settings file that will not parse or will not
    /// write must not fail silently while the switches look saved.
    pub(crate) fn prefs_error(&self) -> Option<String> {
        self.prefs.error().map(str::to_owned)
    }

    /// Shows the top bar, or takes it away, and writes the choice down so the next window opens
    /// the same way.
    #[cfg(target_os = "macos")]
    pub(crate) fn set_top_bar(&mut self, on: bool) {
        self.top_bar = on;
        self.prefs.set_setting(config::Setting::TopBar, on);
    }

    fn set_binding(
        &mut self,
        action: Action,
        shortcut: Option<&Shortcut>,
    ) -> Result<(), ShortcutError> {
        self.keybinds.set(action, shortcut)?;
        self.store
            .edit(|doc| actions_kdl::keybinds::set(doc, &self.keybinds, action));
        Ok(())
    }

    fn record_key(&mut self, action: Action, event: &PhysicalInput) -> bool {
        let recorder = self
            .recorders
            .get_mut(&action)
            .expect("every action has a recorder");
        match recorder.input(event) {
            Outcome::Pass => false,
            Outcome::Consumed => true,
            Outcome::Change(next) => {
                let same = next.as_ref() == self.keybinds.chord(action);
                let result = if same {
                    Ok(())
                } else {
                    self.set_binding(action, next.as_ref())
                };
                self.recorders
                    .get_mut(&action)
                    .expect("every action has a recorder")
                    .finish(next, result);
                true
            }
        }
    }

    fn reset_binding(&mut self, action: Action) {
        self.keybinds.reset(action);
        // Resetting refuses when another action holds the default chord now: the binding
        // stays custom and is not written, and the recorder says why instead of the undo
        // quietly doing nothing every time it is clicked (Sheath's `reset_binding`).
        let refused = self.keybinds.is_custom(action);
        if !refused {
            self.store
                .edit(|doc| actions_kdl::keybinds::set(doc, &self.keybinds, action));
        }
        let recorder = self
            .recorders
            .get_mut(&action)
            .expect("every action has a recorder");
        *recorder = Recorder::default();
        if refused {
            recorder.finish(default_shortcut(action), Err(ShortcutError::Conflict));
        }
    }
}

pub fn setup(s: &mut Window, wake: Waker) {
    s.wake = Some(wake);
}

/// Drains every pane's PTY and rebuilds the frame when it changed. Runs in the frame's poll, so
/// the waker a reader thread holds only has to ask for the next frame.
pub fn poll(s: &mut Window, _t: f64, tx: &mut Tx) -> bool {
    let dark = s.dark.get();
    let mono = theme::kit(dark).ty.mono;
    // Every tab's shells keep running, on screen or not: a build in a background tab is still a
    // build. The tabs close whatever ended, and the window is its last tab, so the window closes
    // when that one's shell ends, the way Ghostty's window does when its command ends.
    let (redraw, blink) = s.tabs.poll(mono, s.scale.get(), s.wake.as_ref(), dark, tx);
    if s.tabs.is_empty() {
        // The window is over: every shell it held has ended, and the window is its last tab.
        // Quit through Rune instead of ending the process here: its quit path cancels and
        // drains the background GPU warm-up, and if a worker is still wedged in a driver call
        // past the bound it ends the process without running the exit handlers that would
        // tear the driver down underneath it.
        tx.quit();
        return redraw;
    }
    if let Some(wait) = blink {
        tx.wake_after_key(BLINK_WAKE, wait);
    } else {
        tx.cancel_wake(BLINK_WAKE);
    }
    if s.stats_on {
        s.frames += 1;
        let elapsed = s.logged.elapsed();
        if elapsed >= Duration::from_secs(1) {
            let stats = s.tabs.focused().and_then(|term| term.stats());
            if let Some(stats) = stats {
                s.report_stats(stats, elapsed);
            }
        }
    }
    redraw
}

impl Window {
    /// Prints the frame-rate report when a second has passed. The baselines belong to the
    /// terminal they were read from: a focus change starts a fresh interval from the new
    /// terminal's totals instead of subtracting one shell's counters from another's.
    fn report_stats(&mut self, stats: rune_tty::engine::Stats, elapsed: Duration) {
        let identity = self.tabs.focused_identity();
        if identity != self.stats_term {
            self.stats_term = identity;
            self.parsed = stats.parsed;
            self.parse = stats.parse;
            self.readback = stats.readback;
            self.frames = 0;
            self.built.set(Duration::ZERO);
            self.logged = Instant::now();
            return;
        }
        let frames = std::mem::take(&mut self.frames);
        let per_frame = |time: Duration| time.as_secs_f64() * 1000.0 / frames as f64;
        let frame = elapsed.as_secs_f64() * 1000.0 / frames as f64;
        let parse = per_frame(stats.parse - self.parse);
        let readback = per_frame(stats.readback - self.readback);
        let built = per_frame(self.built.take());
        // What is left of the frame once parsing, readback and the view build are taken
        // out: Rune's layout, paint encoding, the GPU pass and any idle wait.
        let rest = (frame - parse - readback - built).max(0.0);
        let parsed = (stats.parsed - self.parsed) as f64;
        let rate = parsed / elapsed.as_secs_f64() / (1024.0 * 1024.0);
        eprintln!(
            "term: {frames} fps ({frame:.0} ms): parse {parse:.1}, readback {readback:.1}, \
             view {built:.1}, rest {rest:.1} ms | {rate:.1} MiB/s, queue {} KiB, lag {} ms",
            stats.queued / 1024,
            stats.lag.as_millis()
        );
        self.parsed = stats.parsed;
        self.parse = stats.parse;
        self.readback = stats.readback;
        self.logged = Instant::now();
    }
}

pub fn on_key(s: &mut Window, event: &KeyEvent, tx: &mut Tx) -> bool {
    // The command bar's field takes the keys it needs while it has it, and the palette chord
    // closes it again.
    if s.palette.is_some() {
        return s.palette_key(event, tx);
    }
    if s.settings.is_some() {
        if matches!(event.key, Key::Escape) {
            s.close_settings();
            return true;
        }
        return false;
    }
    // A shell with the keyboard keeps every key it can use, Ctrl-C and Escape included. While it
    // has focus only the pane's own chords — copy, paste and select-all, checked first as
    // Sheath checks its terminal's chords upfront — and the window's own chords reach the
    // window; everything else is typed into the shell.
    let typing = s.tabs.focused().is_some_and(|term| term.focus);
    if let Some(action) = routed_action(&s.keybinds, typing, event) {
        s.run(action, tx);
        return true;
    }
    let Some(term) = s.tabs.focused_mut() else {
        return false;
    };
    let taken = term.key(event);
    // Escape dismissing a selection moves rows the shell knows nothing about, and the frame's
    // poll has already run by the time this key is routed: without a wake the wash stays on
    // screen until something else draws.
    if taken {
        s.wake_frame(tx);
    }
    taken
}

impl PaletteHost<Action> for Window {
    fn palette(&self) -> &Palette {
        self.palette
            .as_ref()
            .expect("the open command bar has a field")
    }

    fn palette_mut(&mut self) -> &mut Palette {
        self.palette
            .as_mut()
            .expect("the open command bar has a field")
    }

    fn keybinds(&self) -> &Keybinds<Action> {
        &self.keybinds
    }

    fn palette_action(&self) -> Action {
        Action::CommandBar
    }

    fn palette_enabled(&self, _action: Action) -> bool {
        true
    }

    fn palette_run(&mut self, action: Action, tx: &mut Tx) {
        self.run(action, tx);
    }

    fn palette_close(&mut self) {
        self.palette = None;
    }
}

impl KeybindHost<Action> for Window {
    fn recorder(&self, action: Action) -> Option<&Recorder> {
        self.recorders.get(&action)
    }

    fn begin_recording(&mut self, action: Action) {
        self.recorders
            .get_mut(&action)
            .expect("every action has a recorder")
            .begin();
    }

    fn keybinds(&self) -> &Keybinds<Action> {
        &self.keybinds
    }

    fn record_key(&mut self, action: Action, event: &PhysicalInput) -> bool {
        Window::record_key(self, action, event)
    }

    fn reset_binding(&mut self, action: Action) {
        Window::reset_binding(self, action);
    }

    fn keybinds_saved_in(&self) -> Option<String> {
        Some(self.store.path().display().to_string())
    }

    fn keybinds_error(&self) -> Option<String> {
        self.store.error().map(str::to_owned)
    }
}

fn main() {
    // `--version`, as every launcher answers it: standalone it prints and leaves, no
    // window; anywhere else before `--` (after a folder, say) it is a usage error
    // rather than a flag silently ignored on the way into the GUI.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let before_dd: Vec<&std::ffi::OsString> = argv
        .iter()
        .take_while(|arg| arg.as_os_str() != "--")
        .collect();
    if before_dd.iter().any(|arg| arg.as_os_str() == "--version") {
        if argv.len() == 1 {
            println!("avar {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        eprintln!("usage: avar [FOLDER]");
        std::process::exit(2);
    }
    rune::set_app_id("dev.sheath.Avar");
    let (fonts, families) = rune_tty::fonts::spec();
    rune::run(rune::AppSpec {
        min_size: Some((480.0, 240.0)),
        fonts,
        families,
        on_key: Some(on_key),
        poll: Some(poll),
        setup: Some(setup),
        ..rune::AppSpec::new("Avar", (1180.0, 760.0), Window::start, frame::view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_tty::engine::Stats;

    fn stats(parsed: u64, parse: Duration) -> Stats {
        Stats {
            queued: 0,
            lag: Duration::ZERO,
            parsed,
            parse,
            readback: Duration::ZERO,
        }
    }

    #[test]
    fn a_focus_change_restarts_the_stats_baselines_instead_of_underflowing() {
        let mut window = Window::start();
        window.tabs = Tabs::new(std::env::temp_dir());
        window.tabs.split(crate::panes::Side::Right);
        window.stats_on = true;

        window.frames += 1;
        window.report_stats(stats(100, Duration::from_millis(5)), Duration::from_secs(1));
        assert_eq!(window.parsed, 100);

        window.frames += 1;
        window.report_stats(stats(200, Duration::from_millis(8)), Duration::from_secs(1));
        assert_eq!(window.parsed, 200);
        assert_eq!(window.parse, Duration::from_millis(8));

        // Focus the older, less busy block: its totals are smaller than the baselines left by
        // the newer one, which used to underflow the subtraction.
        window.tabs.focus_block(1, 1);
        window.frames += 1;
        window.report_stats(stats(10, Duration::from_millis(1)), Duration::from_secs(1));
        assert_eq!(window.parsed, 10);
        assert_eq!(window.parse, Duration::from_millis(1));
    }
}
