//! A terminal for Rune apps: Ghostty's VT core for the screen, a PTY for the shell, and one
//! streamed texture (or, behind the `text-renderer` feature, Rune text) for the grid.
//!
//! [`Terminal`] is the pane's state, [`surface`] builds the grid's elements from the frame it
//! holds, and a caller wires whatever input it has to those. The engine is behind the
//! `ghostty` feature (on by default here, so a terminal crate builds a terminal), so a build
//! without it keeps the pane's types, says so in the pane instead of a shell, and never
//! builds libghostty — the shape the web build always had.
//!
//! ```no_run
//! use rune_tty::{Terminal, surface};
//! # fn view(t: &Terminal, k: &'static rune_kit::Kit) -> rune::El {
//! let screen = surface::screen_of(t, 1.0, k);
//! # screen
//! # }
//! ```

pub mod fonts;
pub mod grid;
mod pane;
#[cfg_attr(not(has_engine), allow(dead_code))]
pub mod shapes;

#[cfg(has_engine)]
pub mod engine;
#[cfg(all(has_engine, not(feature = "text-renderer")))]
pub mod raster;
pub mod surface;

pub use surface::{layout_screen, screen_of, terminal_cell, terminal_drag, wire};

#[cfg(any(feature = "text-renderer", not(has_engine)))]
mod rows;

#[cfg(not(target_arch = "wasm32"))]
use std::process::Command;

#[cfg(has_engine)]
use ghostty_vt::style::RgbColor;

pub use pane::{COLLAPSE_DRAG, Drain, MAX_HEIGHT, MIN_HEIGHT, Terminal, split};

/// The faces the pane draws with: Inter (variable, so every weight) and, off the web, IBM Plex
/// Mono Regular for the grid, at the weight the theme's `mono` style asks for. The theme also
/// ships Plex Mono Medium, which nothing asks for, and carrying it costs the web build about
/// 157 KB, 55 KB compressed. The order is `rune_theme_opencode::FONTS`: Inter, Plex Mono Regular,
/// Plex Mono Medium, pinned by the Rune revision in Cargo.toml. A Nerd Font installed on the
/// system joins this list at launch as the terminal's fallback for the icons only it draws; see
/// [`fonts`].
///
/// The web build embeds only Inter: dropping Plex Mono Regular from the wasm saves its 155,940
/// raw bytes there, and the browser fetches it from `MONO_URL` instead (`scripts/web` copies the
/// file beside the bundle). That is safe because the one `[1]` index, the raster atlas's
/// `PRIMARY`, lives in the `has_engine` module the web build never compiles — `has_engine` is
/// false on wasm32, where the text renderer shapes rows with Rune and needs the face registered,
/// which the URL fetch does. Native builds keep both faces embedded.
#[cfg(target_arch = "wasm32")]
pub const FONTS: &[&[u8]] = &[rune_theme_opencode::FONTS[0]];
#[cfg(not(target_arch = "wasm32"))]
pub const FONTS: &[&[u8]] = &[rune_theme_opencode::FONTS[0], rune_theme_opencode::FONTS[1]];

/// The Plex Mono Regular face the web build fetches by URL, beside the page: `scripts/web`
/// copies the theme's file into the bundle under this name, and `launch` registers it with
/// `App::font_url`, so the first frame waits for it the way it waited for the embedded bytes.
#[cfg(target_arch = "wasm32")]
pub const MONO_URL: &str = "./IBMPlexMono-Regular.ttf";

/// The screen's horizontal padding: the pointer's local points include it, a cell does not.
/// Kept small: a terminal wants its columns, and the pane's own edge already separates it.
pub(crate) const PAD: f32 = 6.0;

/// Progress a program reported for its own work (OSC 9;4). The pane's header draws it, so a
/// long build or download shows how far along it is without a prompt of its own.
#[cfg_attr(not(has_engine), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub kind: ProgressKind,
    /// The percentage the program reported, when it reported one.
    pub percent: Option<u8>,
}

/// Which state a [`Progress`] report is in.
#[cfg_attr(not(has_engine), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressKind {
    /// Determinate work.
    Set,
    /// Work with no percentage to show.
    Indeterminate,
    /// Work the program paused.
    Pause,
    /// Work that failed.
    Error,
}

/// The colours the terminal hands libghostty as its defaults: what an unstyled cell draws in,
/// and what `OSC 10`/`11` report. The view paints the same pair, so the grid and the pane agree.
#[cfg_attr(not(has_engine), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Theme {
    #[cfg(has_engine)]
    pub fg: RgbColor,
    #[cfg(has_engine)]
    pub bg: RgbColor,
    #[cfg(has_engine)]
    pub cursor: RgbColor,
}

/// The theme's terminal colours, taken from the same kit the pane draws with.
#[cfg(has_engine)]
pub fn theme(dark: bool) -> Theme {
    let kit = rune_theme_opencode::kit(dark);
    Theme {
        fg: rgb(kit.c.text_base),
        bg: rgb(kit.c.bg_base),
        cursor: rgb(kit.c.text_accent),
    }
}

/// Installs the shell-integration scripts and the terminfo entry a spawned shell is
/// handed, so a cold first run does those file writes on a background thread instead
/// of inside the first poll that starts a shell — call it from a thread spawned at
/// launch, as the standalone window does. Warm, each install is one `.complete`
/// stat, and ghostty-vt stages and renames, so a spawn racing the warm-up still gets
/// the complete set either way.
#[cfg(has_engine)]
pub fn prewarm_shell_resources() {
    let _ = ghostty_vt::shell_integration::resources_dir();
    let _ = ghostty_vt::terminfo::dir();
}

/// A build with no engine has no cells to colour: the empty theme the pane's poll is handed
/// and ignores, so a caller polls the same way on every build.
#[cfg(all(not(has_engine), not(target_arch = "wasm32")))]
pub fn theme(_dark: bool) -> Theme {
    Theme::default()
}

#[cfg(has_engine)]
fn rgb(color: rune::Color) -> RgbColor {
    let encode = rune::color::srgb_encode;
    let byte = |value: f32| (encode(value) * 255.0).round().clamp(0.0, 255.0) as u8;
    RgbColor {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

/// Opens a link a program printed (OSC 8). A URL is handed to the platform's launcher as
/// written, but only for the schemes a terminal's links actually use: a program must not be able
/// to talk the viewer into launching an arbitrary handler.
#[cfg(target_arch = "wasm32")]
pub(crate) fn open_url(_url: &str) -> Result<(), String> {
    Err("A browser tab can’t open links from the demo folder.".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_url(url: &str) -> Result<(), String> {
    if !["http://", "https://", "mailto:", "file://"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        return Err(format!("Not a link this app opens: {url}"));
    }
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(url);
    spawn_detached(command, url)
}

/// Starts a program without waiting for it, detached from the viewer's own console.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_detached(mut command: Command, label: &str) -> Result<(), String> {
    // The launched program, and whatever it forks (a browser's zygote, say), must not write to
    // the app's own console: its log lines would land in the terminal the app was started from,
    // and once that pipe closes a stray write surfaces there as "Broken pipe".
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
        Err(err) => Err(format!("Couldn’t open {label}: {err}")),
    }
}
