//! The command line that is not the window: `--version` and `--help`, answered before
//! Rune starts so a release build (no tooling flags) answers them as a tooling build does.

pub(crate) const USAGE: &str = "\
usage: avar [FOLDER|FILE]
       avar --version
       avar --help";

/// A command that replaces the window entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trailer {
    Version,
    Help,
}

/// Which trailer command `argv` spells, exactly: `--version`, `--help` and `-h` count
/// only before `--` (a folder named `--` ends the flag reading the way every launcher's
/// does), and only standalone; anywhere else they are a usage error rather than flags
/// silently ignored on the way into the GUI. `Err` is a trailer word with any other
/// words around it; `None` is no trailer at all.
pub(crate) fn classify_trailer(argv: &[std::ffi::OsString]) -> Option<Result<Trailer, ()>> {
    let mut before_dd = argv.iter().take_while(|arg| arg.as_os_str() != "--");
    let asked = before_dd.any(|arg| {
        matches!(
            arg.as_os_str().to_str(),
            Some("--version" | "--help" | "-h")
        )
    });
    if !asked {
        return None;
    }
    if argv.len() != 1 {
        return Some(Err(()));
    }
    Some(Ok(
        match argv.first().and_then(|arg| arg.as_os_str().to_str()) {
            Some("--version") => Trailer::Version,
            _ => Trailer::Help,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{Trailer, classify_trailer};

    fn argv(words: &[&str]) -> Vec<OsString> {
        words.iter().map(|word| OsString::from(*word)).collect()
    }

    #[test]
    fn a_trailer_takes_exactly_its_word() {
        assert_eq!(
            classify_trailer(&argv(&["--version"])),
            Some(Ok(Trailer::Version)),
            "standalone --version is answered before any window"
        );
        for word in ["--help", "-h"] {
            assert_eq!(
                classify_trailer(&argv(&[word])),
                Some(Ok(Trailer::Help)),
                "standalone {word} is answered before any window"
            );
        }
        for args in [
            argv(&["--version", "extra"]),
            argv(&["--help", "extra"]),
            argv(&["-h", "extra"]),
            argv(&["/tmp", "--version"]),
            argv(&["/tmp", "--help"]),
            argv(&["--help", "--"]),
        ] {
            assert_eq!(
                classify_trailer(&args),
                Some(Err(())),
                "trailing or preceding words are a usage error: {args:?}"
            );
        }
        assert_eq!(
            classify_trailer(&argv(&["/tmp"])),
            None,
            "a folder is no trailer"
        );
        assert_eq!(
            classify_trailer(&argv(&["--", "--help"])),
            None,
            "after `--` a trailer word is a word, not a flag"
        );
        assert_eq!(classify_trailer(&[]), None);
    }
}
