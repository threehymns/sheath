//! How the process command line is split between the picker, Rune, and a flag neither owns.
//!
//! Rune reads its developer flags from the same command line, wherever they appear, and takes a
//! `--help` in a value's place as its own: a dialog titled `--help` would print Rune's help and
//! end the process before the picker ran. Splitting the two apart first keeps every picker value
//! with the option that named it, and Rune is handed the rest through `App::args`.

use std::sync::OnceLock;

/// The command line as the picker, Rune and a mistyped flag each read it, worked out once so the
/// launch, the window and the app read the same split.
static ARGUMENTS: OnceLock<Reading> = OnceLock::new();

/// The command line in its three parts.
struct Reading {
    /// The picker's own arguments.
    picker: Vec<String>,
    /// The arguments Rune reads.
    rune: Vec<String>,
    /// The first `--flag` neither of them reads, if there is one.
    unknown: Option<String>,
}

/// The process command line, read once.
fn reading() -> &'static Reading {
    ARGUMENTS.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Lossy, as Rune's `decode_argv` reads the process line: `args()` would panic on
            // a non-UTF-8 word. Flags need no bytes past UTF-8; a path value so spelled is
            // mangled rather than fatal, and the exact bytes still arrive encoded
            // (`--in-encoded`, `--filter-out-encoded`) where a caller needs them.
            let argv: Vec<String> = std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            classify(&argv)
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The page hands Rune its arguments; there is no process command line to split.
            Reading {
                picker: rune::extra_args().to_vec(),
                rune: Vec::new(),
                unknown: None,
            }
        }
    })
}

/// The picker's own arguments: everything from `--pick` on, less Rune's flags.
pub fn command_line() -> &'static [String] {
    &reading().picker
}

/// The arguments Rune reads: the command line without the picker's own.
pub fn rune_args() -> &'static [String] {
    &reading().rune
}

/// The first `--flag` on the process command line that neither the picker nor Rune reads, so a
/// misspelt option is refused rather than reaching Rune's unused extras.
pub fn unknown_flag() -> Option<&'static str> {
    reading().unknown.as_deref()
}

/// The two halves of `args`, as the window and the app read them.
#[cfg(test)]
pub(crate) fn split(args: &[String]) -> (Vec<String>, Vec<String>) {
    let reading = classify(args);
    (reading.picker, reading.rune)
}

/// The first `--flag` in `args` that neither the picker nor Rune reads.
#[cfg(test)]
pub(crate) fn unknown(args: &[String]) -> Option<String> {
    classify(args).unknown
}

/// Reads `args` into the picker's arguments, Rune's, and the first flag neither of them owns.
///
/// A picker option is the picker's wherever it appears, with the word it reads; Rune's own flags
/// stay with Rune, with the word each of them reads; everything else after `--pick` is the
/// picker's too, and `parse` refuses it when it is not one of its options. Before `--pick` a bare
/// word is a folder to open or a word Rune passes on, while a `--flag` no one reads is a
/// misspelling worth naming rather than dropping.
fn classify(args: &[String]) -> Reading {
    let mut reading = Reading {
        picker: Vec::new(),
        rune: Vec::new(),
        unknown: None,
    };
    let mut asked = false;
    // The picker option just read wants the word after it, whatever that word looks like.
    let mut wanted = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if wanted {
            reading.picker.push(arg.clone());
            wanted = false;
            index += 1;
            continue;
        }
        if name == "--pick" {
            // From here on every word that is not Rune's is the picker's.
            asked = true;
            reading.picker.push(arg.clone());
            index += 1;
            continue;
        }
        if picker_option(name) {
            // `--in /tmp --pick` names the folder before it names the dialog.
            wanted = picker_value(name) && !arg.contains('=');
            reading.picker.push(arg.clone());
            index += 1;
            continue;
        }
        if passed_through(name) {
            // Rune hands this one to the app instead of reading it, before or after `--pick`.
            reading.rune.push(arg.clone());
            index += 1;
            continue;
        }
        if let Some(kind) = rune_flag(name) {
            reading.rune.push(arg.clone());
            let inline = arg.contains('=');
            // An optional value is only Rune's when the next word is not another flag.
            let takes_next = !inline
                && match kind {
                    RuneFlag::Required => true,
                    RuneFlag::Optional => args
                        .get(index + 1)
                        .is_some_and(|next| !next.starts_with('-')),
                    RuneFlag::None => false,
                };
            if takes_next {
                index += 1;
                if let Some(value) = args.get(index) {
                    reading.rune.push(value.clone());
                }
            }
            index += 1;
            continue;
        }
        if !asked && reading.unknown.is_none() && name.starts_with("--") && name != "--" {
            reading.unknown = Some(name.to_owned());
        }
        if asked {
            reading.picker.push(arg.clone());
        } else {
            reading.rune.push(arg.clone());
        }
        index += 1;
    }
    reading
}

/// Whether Rune passes `name` on to the app instead of reading it. `--version` is the one flag
/// every launcher understands, and Rune leaves it in `extra_args`, so it is not a misspelling.
fn passed_through(name: &str) -> bool {
    name == "--version"
}

/// Whether `name` is one of the picker's options at all, switch or value.
pub(super) fn picker_option(name: &str) -> bool {
    matches!(name, "--multiple" | "--non-modal" | "--print0") || picker_value(name)
}

/// Whether the picker option `name` reads the word after it, as `cli::parse` reads them. A value
/// is the picker's even when it is spelled like one of Rune's flags: a dialog titled `--help`
/// is a dialog titled `--help`.
fn picker_value(name: &str) -> bool {
    matches!(
        name,
        "--name"
            | "--name-encoded"
            | "--in"
            | "--in-encoded"
            | "--filter"
            | "--filter-encoded"
            | "--choice-encoded"
            | "--filter-current"
            | "--filter-out"
            | "--filter-out-encoded"
            | "--accept-label"
            | "--title"
            | "--parent-window"
    )
}

/// The words one of Rune's own flags reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RuneFlag {
    None,
    Required,
    Optional,
}

/// Which of Rune's flags `name` is, when it is one at all. A release build with no tooling
/// lists none, which is what Rune parses there too.
fn rune_flag(name: &str) -> Option<RuneFlag> {
    let flag = rune::tooling::Args::flags()
        .iter()
        .find(|flag| flag.name == name || flag.short == Some(name))?;
    match flag.value {
        rune::tooling::FlagValue::None => Some(RuneFlag::None),
        rune::tooling::FlagValue::Required(_) => Some(RuneFlag::Required),
        rune::tooling::FlagValue::Optional(_) => Some(RuneFlag::Optional),
        _ => Some(RuneFlag::Required),
    }
}
