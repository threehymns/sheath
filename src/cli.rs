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
       sheath --portal
       sheath --version
       sheath --help";

/// Handles the command lines this binary answers without a window, and returns the status to
/// exit with. `None` means the browser should open.
pub fn run() -> Option<i32> {
    let args = argv_lossy(std::env::args_os().skip(1));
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

/// The process arguments as lossy text, the way Rune's own `decode_argv` reads them: a flag
/// never needs bytes past UTF-8 to be recognised, and a path value spelled with bytes that are
/// not UTF-8 is mangled (replacement characters) rather than panicking the way `args()` would.
/// The exact path still travels the portal's way (`--in-encoded` and friends), which this
/// reading never touches.
pub(crate) fn argv_lossy(args: impl IntoIterator<Item = std::ffi::OsString>) -> Vec<String> {
    args.into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// A command that replaces the window entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trailer {
    Install,
    Uninstall,
    Serve,
    Version,
    Help,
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
        // Standalone only: `--version` after `--pick` stays Rune's pass-through in the
        // picker's classification, so a picker launched with it still opens its dialog.
        "--version" if args.len() == 1 => Some(Ok(Trailer::Version)),
        "--version" => Some(Err(())),
        // Standalone only, like `--version`: `--help` after `--pick` stays Rune's
        // pass-through in the picker's classification, so a picker launched with
        // it still opens its dialog. Run before `unknown_flag`, which in a
        // release build (no Rune tooling) lists no flags and would refuse this.
        "--help" | "-h" if args.len() == 1 => Some(Ok(Trailer::Help)),
        "--help" | "-h" => Some(Err(())),
        _ => None,
    }
}

/// The commands that replace the window entirely.
fn trailer(args: &[String]) -> Option<i32> {
    Some(match classify_trailer(args)? {
        Ok(Trailer::Install) => status(crate::portal::install::install()),
        Ok(Trailer::Uninstall) => status(crate::portal::install::uninstall()),
        Ok(Trailer::Serve) => status(portal_backend::serve()),
        Ok(Trailer::Version) => {
            println!("sheath {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(Trailer::Help) => {
            println!("{USAGE}");
            0
        }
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

#[cfg(test)]
mod tests {
    use super::{Trailer, classify_trailer};

    #[cfg(unix)]
    use super::argv_lossy;

    #[test]
    fn standalone_help_is_a_trailer_and_help_after_pick_is_not() {
        let words = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        for word in ["--help", "-h"] {
            assert_eq!(
                classify_trailer(&words(&[word])),
                Some(Ok(Trailer::Help)),
                "standalone {word} is answered before any window"
            );
            assert_eq!(
                classify_trailer(&words(&[word, "extra"])),
                Some(Err(())),
                "{word} with trailing words is a usage error"
            );
            assert_eq!(
                classify_trailer(&words(&["--pick", word])),
                None,
                "{word} after --pick is no trailer: it stays Rune's pass-through"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_argument_is_lossy_text_not_a_panic() {
        use std::os::unix::ffi::OsStringExt;

        let decoded = argv_lossy([
            std::ffi::OsString::from("--pick"),
            std::ffi::OsString::from_vec(b"/tmp/\xff".to_vec()),
        ]);
        assert_eq!(decoded[0], "--pick", "flags survive untouched");
        assert!(
            decoded[1].starts_with("/tmp/") && decoded[1].contains('\u{fffd}'),
            "the bytes that are not UTF-8 become replacement characters: {:?}",
            decoded[1]
        );
    }
}
