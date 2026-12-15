mod app;
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
mod clock;
mod config;
mod drives;
mod format;
mod icons;
mod keybinds;
mod notice;
mod places;
#[cfg(not(target_arch = "wasm32"))]
mod portal;
mod rules;
mod session;
mod settings;
mod stall;
mod system_icons;
mod ui;
mod vfs;
mod views;

#[cfg(test)]
mod tests;

use rune::AppSpec;

// The faces come from the terminal crate's own list, which owns why the theme's third face is
// left out: see `rune_tty::FONTS`.
/// Opens Sheath's window. Shared by the desktop binary and the browser entry point, so both
/// builds start the same app from the same spec.
pub fn launch() {
    // Seed Rune with the last run's desktop appearance where asking the portal is a wait
    // (Linux over D-Bus): the first frame draws with the seed at once instead of blocking
    // on the portal worker's first answer, and a seed the desktop has since changed past
    // costs one redraw when the answer lands. The keeper fires only on a changed answer;
    // it records the newest one for the session write to adopt (see session::appearance).
    #[cfg(target_os = "linux")]
    rune::last_appearance(session::appearance_seed(), session::keep_appearance);
    // Start Rune's system-font warm-up on its background thread before the window builds: on
    // Linux it builds the fontconfig registry and preloads the common symbol, emoji and CJK
    // fallbacks there, so a headless `--script` run's first uncovered glyph meets a build
    // already in flight instead of building the registry synchronously on its first frame.
    // Cheap and once-only, and a no-op where system fonts are off and on the platforms whose
    // registry needs no eager build. In `launch`, not `main`: `--version` and the portal
    // trailers are answered in `cli::run` before `launch` is reached, so they never pay it.
    rune::text::prewarm_system_fonts();
    rune::set_app_id("dev.sheath.Sheath");
    // Names in any script: Han characters take the regional forms of the reader's own
    // language — Japanese under a Japanese interface, Korean under Korean — so the OS's
    // most-preferred language (the browser's `navigator.languages` on web) becomes the
    // text language before any window shapes text. Rune does not wire this itself; it
    // loads the matching system CJK faces on demand, and no preferred language leaves
    // the default forms.
    let languages = rune::system_languages();
    rune::text::set_language(languages.first().map(String::as_str));
    let (fonts, families) = rune_tty::fonts::spec();
    let app = rune::App::new(AppSpec {
        min_size: Some((1000.0, 600.0)),
        fonts,
        families,
        on_key: Some(app::on_key),
        poll: Some(app::poll),
        setup: Some(app::setup),
        scenes: &[
            ("settings", |s: &mut app::App| {
                s.open_tab(app::SettingsTab::General)
            }),
            ("settings-set", |s: &mut app::App| {
                s.toggle_hidden();
                s.open_tab(app::SettingsTab::General)
            }),
        ],
        ..AppSpec::new("Sheath", (1180.0, 760.0), app::App::new, ui::view)
    })
    .on_visibility(app::on_visibility)
    .on_close(app::on_close);
    // The web bundle embeds only Inter (see `rune_tty::FONTS`); its mono face is fetched from
    // beside the page, and the first frame waits for it. Chained here, ahead of the picker
    // branches below, so no launch path drops it.
    #[cfg(target_arch = "wasm32")]
    let app = app.font_url(rune_tty::MONO_URL);
    // A picker is a short-lived dialog that opens and is gone: it stays on the CPU renderer
    // (`CpuFirst::Only`) rather than starting Rune's idle GPU handover, so no GPU device is
    // created just to hand over to and discard. A frame that hits a GPU-only feature still
    // escalates. Browser launches keep the default, as below: picker requests are native-only.
    #[cfg(not(target_arch = "wasm32"))]
    let app = if app::pick::requested() {
        app.cpu_first(rune::CpuFirst::Only)
    } else {
        app
    };
    // Rune reads its developer flags from the process command line. The picker's own arguments
    // are kept apart from them and read here, so a dialog titled `--help` is a title rather than
    // the tooling parser's help, and a title is never mistaken for one of Rune's flags.
    #[cfg(not(target_arch = "wasm32"))]
    let app = app.args(app::pick::rune_args().iter().cloned());
    // Every normal quit ends in Rune's fast exit, before `main` can read the picker's status, so
    // the status has to leave through the exit itself.
    #[cfg(not(target_arch = "wasm32"))]
    rune::fast_exit(exit_with_pick_status);
    // A picker for another app's dialog belongs to the window that asked: the portal passes
    // that window's X11 XID or Wayland xdg-foreign handle, and Rune maps the picker as its
    // transient child before the first frame.
    #[cfg(target_os = "linux")]
    let app = match app::pick::request() {
        Some(request) => match request
            .parent_window
            .as_deref()
            .and_then(rune::TransientParent::parse_foreign)
        {
            Some(parent) => app
                .window_options(
                    rune::WindowOptions::default()
                        .transient_for(parent)
                        // A frontend can ask for a dialog that keeps its place beside the window
                        // that asked without taking that window's input.
                        .modal(request.modal),
                )
                .on_window(|window| {
                    // A compositor without the xdg-foreign importer, or a parent that has gone,
                    // leaves the picker merely centred. Say so: otherwise the fallback is silent
                    // and a bug report cannot tell it from a picker that never tried.
                    if let Some(outcome) = window.transient_outcome()
                        && !outcome.is_applied()
                    {
                        eprintln!(
                            "sheath: couldn’t parent the picker to the window that asked: {outcome:?}"
                        );
                    }
                }),
            None => app,
        },
        None => app,
    };
    // A picker that cannot start must report that; Rune's own exit for a missing display is 1,
    // which a picker reserves for cancellation. Every other window keeps the ordinary launch.
    #[cfg(not(target_arch = "wasm32"))]
    if app::pick::requested() {
        if let Err(error) = app.try_run() {
            eprintln!("sheath: {error}");
            app::pick::fail();
        }
        return;
    }
    app.run();
}

/// Ends the process with the picker's status: every normal quit ends in Rune's fast exit, before
/// `main` can read it.
#[cfg(not(target_arch = "wasm32"))]
fn exit_with_pick_status() {
    if let Some(status) = pick_status() {
        std::process::exit(status);
    }
}

/// The status the picker window chose, so `main` can exit with it after the window closes.
#[cfg(not(target_arch = "wasm32"))]
pub fn pick_status() -> Option<i32> {
    app::pick::exit_status()
}

/// Loads the KDL files OPFS kept from the last visit, before the web build opens its window.
#[cfg(target_arch = "wasm32")]
pub async fn hydrate_web() {
    vfs::hydrate().await;
}
