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
    // no reason to refuse the dialog. Picker options the classification routed here with no
    // `--pick` among them are refused rather than silently stripped.
    let picker = crate::app::pick::command_line();
    match crate::app::pick::parse(picker) {
        Ok(Some(_)) => None,
        Ok(None) if picker.is_empty() => None,
        Ok(None) => {
            eprintln!("sheath: picker options need --pick");
            Some(crate::app::pick::FAILED)
        }
        Err(error) => {
            eprintln!("sheath: {error}");
            Some(crate::app::pick::FAILED)
        }
    }
}

/// A command that replaces the window entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trailer {
    Install,
    Uninstall,
    Serve,
}

/// Which trailer command `args` spells, exactly: `portal install|uninstall` is two words and
/// `--portal` is one, so trailing words are a usage error rather than ignored. `Err` is a
/// trailer word misspelt or with trailing args; `None` is no trailer at all.
pub(crate) fn classify_trailer(args: &[String]) -> Option<Result<Trailer, ()>> {
    match args.first()?.as_str() {
        "portal" if args.len() == 2 => match args.get(1).map(String::as_str) {
            Some("install") => Some(Ok(Trailer::Install)),
            Some("uninstall") => Some(Ok(Trailer::Uninstall)),
            _ => Some(Err(())),
        },
        "portal" => Some(Err(())),
        "--portal" if args.len() == 1 => Some(Ok(Trailer::Serve)),
        "--portal" => Some(Err(())),
        _ => None,
    }
}

/// The commands that replace the window entirely.
fn trailer(args: &[String]) -> Option<i32> {
    Some(match classify_trailer(args)? {
        Ok(Trailer::Install) => status(crate::portal::install::install()),
        Ok(Trailer::Uninstall) => status(crate::portal::install::uninstall()),
        Ok(Trailer::Serve) => status(portal_backend::serve()),
        Err(()) => {
            eprintln!("{USAGE}");
            crate::app::pick::FAILED
        }
    })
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
