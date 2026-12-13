//! What the command line asked for: the mode, the filters and choices, and the request itself.

use super::glob::{self, glob_matches};
use std::path::PathBuf;

/// What the picker is choosing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Files, from the folder on screen.
    #[default]
    Open,
    /// A name in the folder on screen; the save itself creates nothing, though New Folder can
    /// make a folder to hold the name.
    Save,
    /// The folder on screen itself.
    Folder,
}

impl Mode {
    /// The accept button's label for this mode.
    pub fn accept_label(self) -> &'static str {
        match self {
            Mode::Open => "Open",
            Mode::Save => "Save",
            Mode::Folder => "Select Folder",
        }
    }

    /// The window title for this mode.
    pub fn title(self) -> &'static str {
        match self {
            Mode::Open => "Open",
            Mode::Save => "Save",
            Mode::Folder => "Choose a Folder",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Mode> {
        match value {
            "open" => Some(Mode::Open),
            "save" => Some(Mode::Save),
            "folder" => Some(Mode::Folder),
            _ => None,
        }
    }
}

/// One entry of the filter dropdown: a label and the name globs it accepts.
#[derive(Clone, Debug)]
pub struct Filter {
    pub label: String,
    pub globs: Vec<String>,
    /// Each glob compiled once, parallel to `globs`: matching a name must not re-tokenise the
    /// patterns for every row of every view build.
    pub(crate) compiled: Vec<glob::CompiledGlob>,
}

impl Filter {
    /// A filter from its label and globs, compiling each glob for matching.
    pub fn new(label: impl Into<String>, globs: Vec<String>) -> Self {
        let compiled = globs
            .iter()
            .map(|pattern| glob::CompiledGlob::compile(pattern))
            .collect();
        Self {
            label: label.into(),
            globs,
            compiled,
        }
    }

    /// Whether a name passes any of this filter's globs, ignoring case. An empty glob list
    /// accepts everything, as it always has. `globs` is public, so a caller that changes how
    /// many globs it holds (which desyncs `compiled`) falls back to the strings as written.
    pub(crate) fn matches_name(&self, name: &str) -> bool {
        if self.globs.is_empty() {
            return true;
        }
        if self.compiled.len() != self.globs.len() {
            return self.globs.iter().any(|glob| glob_matches(glob, name));
        }
        if name.is_ascii() {
            // An ASCII-compiled glob matches byte-wise with no allocation. A non-ASCII glob
            // against an ASCII name goes through the string matcher, which lowers by char.
            self.compiled
                .iter()
                .zip(&self.globs)
                .any(|(glob, pattern)| {
                    if glob.is_ascii() {
                        glob.matches(name)
                    } else {
                        glob_matches(pattern, name)
                    }
                })
        } else {
            // Lower the name once for every glob, not once per glob: lowering can expand a
            // char, and a non-ASCII char can lower to ASCII, so no glob is skipped here.
            let lowered: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
            self.compiled
                .iter()
                .any(|glob| glob.matches_lowered(&lowered))
        }
    }
}

/// One control the portal's frontend asked the dialog for: a check button when `values` is
/// empty, a combo box otherwise. The answer names it by `id` and carries a value id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// A combo's values as (id, label) pairs; empty for the protocol's boolean special case.
    pub values: Vec<(String, String)>,
    /// The value the frontend wants selected first; empty lets the dialog choose one.
    pub selected: String,
}

/// What the command line asked for.
#[derive(Clone, Debug)]
pub struct Request {
    pub mode: Mode,
    pub multiple: bool,
    /// Whether the dialog takes the input of the window that asked; the portal's `modal` option
    /// defaults to yes, and `--non-modal` is the frontend saying otherwise.
    pub modal: bool,
    pub print0: bool,
    /// The name the Save field starts with.
    pub name: String,
    /// That name's exact bytes, when it is not UTF-8: the field shows their lossy reading and
    /// the answer is these, so the file the request named is the file chosen.
    pub name_bytes: Option<PathBuf>,
    pub filters: Vec<Filter>,
    /// The filter the dialog starts on, when the portal asked for one.
    pub filter_current: Option<usize>,
    /// The file the chosen filter's index is written to, for the portal's answer.
    pub filter_out: Option<PathBuf>,
    /// The button label the caller asked for, when it named one.
    pub accept_label: Option<String>,
    pub start: Option<PathBuf>,
    /// The title the caller named for the dialog, when it named one.
    pub title: Option<String>,
    /// The window that asked, so the dialog can belong to it.
    pub parent_window: Option<String>,
    /// The combo boxes and check buttons the dialog draws; empty when the caller named none.
    pub choices: Vec<Choice>,
}
