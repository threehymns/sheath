//! The command line that is not the window: `sheath portal install`, `portal uninstall`, and
//! `--portal`, the headless backend `xdg-desktop-portal` activates.
//!
//! Everything that opens a window falls through to `rune::run`, which is why this runs before
//! `launch`: a subcommand must never wait for a display.

const USAGE: &str = "\
usage: sheath [FOLDER|FILE]
       sheath --pick [--pick=open|save|folder] [--multiple] [--non-modal] [--print0]
                     [--name NAME] [--filter LABEL:GLOB,GLOB] [--in DIR]
                     [--title TITLE] [--parent-window HANDLE]
       sheath portal install
       sheath portal uninstall
       sheath --portal";

/// Handles the command lines this binary answers without a window, and returns the status to
/// exit with. `None` means the browser should open.
pub fn run() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(command) = trailer(&args) {
        return Some(command);
    }
    // A flag neither the picker nor Rune reads is a misspelling: name it here instead of
    // handing it to Rune, which passes unknown words on to an app argument nobody reads back.
    if let Some(flag) = crate::app::pick::unknown_flag() {
        eprintln!("sheath: {flag} is not an option");
        return Some(crate::app::pick::FAILED);
    }
    // The picker's own arguments, not Rune's: a tooling flag after `--pick` is Rune's and is
    // no reason to refuse the dialog.
    match crate::app::pick::parse(crate::app::pick::command_line()) {
        Ok(_) => None,
        Err(error) => {
            eprintln!("sheath: {error}");
            Some(crate::app::pick::FAILED)
        }
    }
}

/// The commands that replace the window entirely.
fn trailer(args: &[String]) -> Option<i32> {
    match args.first()?.as_str() {
        "portal" => Some(match args.get(1).map(String::as_str) {
            Some("install") => status(crate::portal::install::install()),
            Some("uninstall") => status(crate::portal::install::uninstall()),
            _ => {
                eprintln!("{USAGE}");
                crate::app::pick::FAILED
            }
        }),
        "--portal" => Some(status(portal_backend::serve())),
        _ => None,
    }
}

fn status(outcome: Result<(), String>) -> i32 {
    match outcome {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("sheath: {error}");
            crate::app::pick::FAILED
        }
    }
}
