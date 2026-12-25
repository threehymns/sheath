//! The `--pick` mode: the browser as a file picker, for scripts and the portal backend.
//!
//! A picker is the ordinary browser with three differences: it writes no state files, it can
//! create a folder but changes nothing else on disk, and closing it prints the choice and ends
//! the process. That is what the `FileChooser` backend in `crates/portal` runs for every request.
//!
//! ```text
//! sheath --pick [--pick=MODE] [--multiple] [--non-modal] [--print0] [--name NAME]
//!              [--name-encoded NAME] [--filter LABEL:GLOB,GLOB]
//!              [--choice-encoded ID:LABEL:VALUE,...] [--filter-current N]
//!              [--filter-out PATH] [--accept-label LABEL]
//!              [--in DIR] [--title TITLE] [--parent-window HANDLE]
//! ```
//!
//! `MODE` is `open` (the default), `save` or `folder`. A picker option is the picker's wherever
//! it stands, with the word it reads; everything else after `--pick` is the picker's too, while
//! Rune's own flags stay with Rune, so a title of `--help` is a title rather than the tooling
//! parser's help. Chosen paths go to stdout, one per line
//! (`--print0` ends them with NULs instead). The exit status says how it went: `0` chose
//! something, `1` was cancelled, `2` could not run at all.
//!
//! Every mode carries a name-or-path field in the footer, as the desktop dialogs do: a bare name
//! is looked for in the folder on screen and a path may point anywhere. `open` enters a folder
//! the field names and answers a file; `save` answers the name's path; `folder` answers the
//! folder the field names, or the one on screen. A set of rows is listed in the field, its names
//! separated by commas. Typing in the field completes the name or path from the folder it names:
//! Tab takes the highlighted name and a folder's completion keeps the panel open for what is
//! inside it, while New Folder makes the folder the dialog's next place or its answer.

use rune::TextEdit;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::SystemTime;

mod answer;
mod args;
mod cli;
mod glob;
mod keys;
mod name;
mod suggest;

pub use args::{command_line, rune_args, unknown_flag};
#[cfg(test)]
pub(crate) use args::{split, unknown};
pub use cli::{parse, save_name};
pub use glob::glob_matches;

/// The picker request the command line asks for, when it asks for one.
pub fn request() -> Option<Request> {
    Some(settle_start(parse(command_line()).ok().flatten()?))
}

/// A request's start must be a folder that exists now: a frontend can remember one that has
/// since gone, and the dialog opens the nearest surviving folder rather than a window stuck on
/// a place that is no longer there.
pub(crate) fn settle_start(mut request: Request) -> Request {
    if let Some(start) = request.start.as_deref() {
        // A folder that has gone opens the nearest one that survives. When nothing at or above
        // it survives, the dialog still needs somewhere to open, so it takes the home folder,
        // or the root the app's paths hang from.
        request.start = Some(
            crate::app::paths::nearest_folder(start)
                .or_else(crate::app::home_dir)
                .unwrap_or_else(crate::app::paths::root_dir),
        );
    }
    request
}

/// What the last picker in this process decided. Negative until one does, so `main` can tell a
/// picker that closed from a window that was never one.
static STATUS: AtomicI32 = AtomicI32::new(-1);

/// The picker chose something and printed it.
pub const CHOSE: i32 = 0;

/// The picker was cancelled.
pub const CANCELLED: i32 = 1;

/// The picker could not run, or could not print what it chose.
pub const FAILED: i32 = 2;

/// The status `main` exits with, when a picker ran in this process.
pub fn exit_status() -> Option<i32> {
    match STATUS.load(Ordering::Relaxed) {
        code if code >= 0 => Some(code),
        _ => None,
    }
}

/// Whether the command line asks for a picker, so the launch can report a startup failure instead
/// of letting Rune exit the process with its own status.
pub fn requested() -> bool {
    request().is_some()
}

/// Records that the picker could not start, so the process leaves with the failure status.
pub(crate) fn fail() {
    STATUS.store(FAILED, Ordering::Relaxed);
}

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

    fn parse(value: &str) -> Option<Mode> {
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
    /// The `*.ext` fast path, when every glob is a star followed by literal ASCII; `None`
    /// leaves matching to the compiled globs so every other pattern keeps its exact meaning.
    suffixes: Option<SuffixSet>,
}

/// A filter whose every glob is `*` followed by literal ASCII: a name matches when its tail
/// is one of the suffixes, ignoring case. The common image or document filter lists a dozen
/// extensions, so testing them as one packed hash lookup instead of a dozen glob scans keeps
/// the picker's completion filter linear in the name count rather than in names times globs.
#[derive(Clone, Debug)]
struct SuffixSet {
    /// One glob is `*` alone, so every name matches.
    any: bool,
    /// Lowercased suffixes packed most-significant byte first, grouped by byte length and
    /// sorted for a binary search: a couple of integer compares beat hashing each row's tail.
    by_len: Vec<(usize, Vec<u64>)>,
}

impl SuffixSet {
    fn new(globs: &[String]) -> Option<Self> {
        let mut any = false;
        let mut by_len: Vec<(usize, Vec<u64>)> = Vec::new();
        for glob in globs {
            let bytes = glob.as_bytes();
            if bytes.first() != Some(&b'*') || !glob.is_ascii() {
                return None;
            }
            let suffix = &bytes[1..];
            if suffix
                .iter()
                .any(|byte| matches!(*byte, b'*' | b'?' | b'['))
            {
                return None;
            }
            let len = suffix.len();
            if len == 0 {
                any = true;
                continue;
            }
            if len > 8 {
                return None;
            }
            let key = pack_suffix(suffix);
            if let Some((_, keys)) = by_len.iter_mut().find(|(size, _)| *size == len) {
                keys.push(key);
            } else {
                by_len.push((len, vec![key]));
            }
        }
        for (_, keys) in &mut by_len {
            keys.sort_unstable();
            keys.dedup();
        }
        Some(Self { any, by_len })
    }

    #[inline]
    fn matches_ascii(&self, name: &str) -> bool {
        if self.any {
            return true;
        }
        let bytes = name.as_bytes();
        for (len, suffixes) in &self.by_len {
            if bytes.len() >= *len
                && suffixes
                    .binary_search(&pack_suffix(&bytes[bytes.len() - *len..]))
                    .is_ok()
            {
                return true;
            }
        }
        false
    }
}

#[inline]
fn pack_suffix(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0u64, |key, byte| {
        (key << 8) | u64::from(byte.to_ascii_lowercase())
    })
}

impl Filter {
    /// A filter from its label and globs, compiling each glob for matching.
    pub fn new(label: impl Into<String>, globs: Vec<String>) -> Self {
        let compiled = globs
            .iter()
            .map(|pattern| glob::CompiledGlob::compile(pattern))
            .collect();
        let suffixes = SuffixSet::new(&globs);
        Self {
            label: label.into(),
            globs,
            compiled,
            suffixes,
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
            if let Some(suffixes) = &self.suffixes {
                return suffixes.matches_ascii(name);
            }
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

/// One name the footer's field completes to as its user types. The text keeps whatever path
/// prefix was typed (a `~`, an absolute folder), and a folder's text ends with a separator so
/// the next completion looks inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What the field holds once this name is taken.
    pub text: String,
    /// The name itself, the one part the panel shows.
    pub name: String,
    /// Whether the name is a folder.
    pub dir: bool,
}

/// One name of the folder listing completion filters in memory: the raw name (a name the field
/// cannot spell as UTF-8 is never cached, as it was never offered), its lowercase taken once
/// when the folder was read, whether it is a folder, and whether it is a symlink — a link's
/// folder-ness is settled where it matches, as a fresh read settled it.
pub(crate) struct CachedName {
    pub(super) name: String,
    pub(super) lower: String,
    pub(super) dir: bool,
    pub(super) link: bool,
}

/// The last folder listing completion read, keyed by the folder and its modification time: a
/// keystroke that changes only the typed prefix filters these names instead of reading the
/// folder again, and a folder changed on disk reads afresh. The panel is advisory — Accept
/// re-validates the path it answers — so a change a coarse modification time misses for a
/// moment costs a stale suggestion, never a wrong answer.
pub(crate) struct ListingCache {
    pub(super) dir: PathBuf,
    pub(super) mtime: Option<SystemTime>,
    pub(super) names: Vec<CachedName>,
}

/// What the picker's closing decision is, taken in a handler and carried out in `poll` where a
/// `Tx` is at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Accept,
    Cancel,
}

/// The picker window's own state, alongside the browser the rest of the app draws.
pub struct Pick {
    pub mode: Mode,
    pub multiple: bool,
    print0: bool,
    pub filters: Vec<Filter>,
    pub filter: usize,
    /// The private report the portal asked for: the chosen filter's index and the values the
    /// choices were left holding are written there.
    pub(crate) filter_out: Option<PathBuf>,
    /// The caller's own label for the accept button.
    pub accept_label: Option<String>,
    /// Whether the filter sheet is open over the rows.
    pub menu: bool,
    /// The sheet's highlighted row: an index into `filters`, or the catch-all past them.
    pub menu_at: usize,
    /// The file a Save would answer with, once Accept has asked whether to replace it.
    pub confirm: Option<PathBuf>,
    /// The file a double click chose, when that press rather than the field is the answer.
    pub accept: Option<PathBuf>,
    pub name: TextEdit,
    /// The name the footer last wrote: text the footer still owns is this name, or the one it
    /// wrote after a row was adopted.
    mirror: String,
    /// Whether the field belongs to the user's typing rather than to the rows. It starts true
    /// when the request carried a name, and a keystroke makes it true even when the text spells
    /// the mirror again; only adopting a row hands the field back.
    typed: bool,
    /// The exact bytes of `name`, when the request's name could not be spelled as UTF-8.
    name_bytes: Option<PathBuf>,
    pub ask: Option<Ask>,
    /// The title the request named, when it named one instead of taking the mode's.
    title: Option<String>,
    /// The window that asked, when the request named one.
    parent_window: Option<String>,
    /// The request's choices, with the value each control shows now.
    pub choices: Vec<PickChoice>,
    /// The combo whose menu is open over the rows, when one is.
    pub choice_menu: Option<usize>,
    /// The menu's highlighted row: an index into the open combo's values.
    pub choice_at: usize,
    /// The names the field completes to while its user types; empty when nothing fits.
    pub suggestions: Vec<Suggestion>,
    /// The suggestion the keyboard is on.
    pub suggestion_at: usize,
    /// The text the list was built for, so a frame that types nothing costs no read.
    pub(super) suggested_for: String,
    /// The folder the list was built in: a path typed in one folder means another in the next.
    pub(super) suggested_in: PathBuf,
    /// Whether hidden names were shown when the list was built: showing them changes it.
    pub(super) suggested_hidden: bool,
    /// The folder listing the names are filtered from, read once per folder version.
    pub(super) cached_listing: ListingCache,
    /// Whether typing has asked for completion. A row's name or a finished file turns it off.
    pub(super) suggesting: bool,
    /// Whether Up or Down moved through the list, so Return takes the row rather than answering
    /// the dialog.
    pub(super) suggestion_moved: bool,
    // Whether the window title has been set to the mode's; `AppSpec` only carries a fixed one.
    titled: bool,
}

/// A request's choice, with the value its control currently shows. A check button keeps
/// `at = 0` for off and `1` for on; a combo keeps the index of the value it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickChoice {
    pub choice: Choice,
    pub at: usize,
}

impl PickChoice {
    fn new(choice: &Choice) -> PickChoice {
        let at = if choice.values.is_empty() {
            // The protocol's boolean case: only `true` starts a check button on.
            if choice.selected == "true" { 1 } else { 0 }
        } else {
            choice
                .values
                .iter()
                .position(|(id, _)| *id == choice.selected)
                .unwrap_or(0)
        };
        PickChoice {
            choice: choice.clone(),
            at,
        }
    }

    /// The value the answer carries for this choice.
    pub fn value(&self) -> String {
        if self.choice.values.is_empty() {
            (if self.at == 1 { "true" } else { "false" }).to_owned()
        } else {
            self.choice
                .values
                .get(self.at)
                .map(|(id, _)| id.clone())
                .unwrap_or_default()
        }
    }
}

impl Pick {
    pub fn new(request: &Request) -> Pick {
        let mut name = TextEdit::new(request.name.clone());
        if !name.text.is_empty() {
            name.set_selection(0, name.text.len());
        }
        // The field takes the keyboard as the dialog opens, as the desktop pickers do: a name the
        // request carried is there already, selected, so typing replaces it.
        name.focused = true;
        // An index past the filters lands on the last real one, not the catch-all past them:
        // `All files` is a row the user picks, not a silent answer to a stale index.
        let filter = request
            .filter_current
            .unwrap_or(0)
            .min(request.filters.len().saturating_sub(1));
        Pick {
            mode: request.mode,
            multiple: request.multiple,
            print0: request.print0,
            filters: request.filters.clone(),
            filter,
            filter_out: request.filter_out.clone(),
            accept_label: request.accept_label.clone(),
            menu: false,
            menu_at: filter,
            confirm: None,
            accept: None,
            name,
            mirror: request.name.clone(),
            typed: !request.name.is_empty(),
            name_bytes: request.name_bytes.clone(),
            ask: None,
            title: request.title.clone(),
            parent_window: request.parent_window.clone(),
            choices: request.choices.iter().map(PickChoice::new).collect(),
            choice_menu: None,
            choice_at: 0,
            suggestions: Vec::new(),
            suggestion_at: 0,
            suggested_for: String::new(),
            suggested_in: PathBuf::new(),
            suggested_hidden: false,
            cached_listing: ListingCache {
                dir: PathBuf::new(),
                mtime: None,
                names: Vec::new(),
            },
            suggesting: false,
            suggestion_moved: false,
            titled: false,
        }
    }

    /// Whether the field is the user's as it stands now, caught up with the last keystroke or
    /// not: typed text is theirs even when it spells the mirror, and a field the request named
    /// is theirs until a row is adopted.
    pub(super) fn typed_now(&self) -> bool {
        self.typed
            || self.name.text != self.mirror
            || (!self.name.text.is_empty() && !self.name.is_pristine())
    }

    /// Puts `name` in the footer's field as the rows' own text: the keyboard stays where it was
    /// and the whole name is selected, as the desktop pickers select it.
    pub(super) fn show_name(&mut self, name: String) {
        self.stop_suggesting();
        self.mirror = name;
        let focused = self.name.focused;
        self.name = TextEdit::new(self.mirror.clone());
        self.name.focused = focused;
        self.name.set_selection(0, self.name.text.len());
    }

    /// The filter the dropdown shows, when the request named any.
    pub fn filter(&self) -> Option<&Filter> {
        self.filters.get(self.filter)
    }

    /// Whether the completion panel is up now: the user is typing, names fit, and no sheet or
    /// row choice has taken the window over.
    pub fn suggestions_open(&self) -> bool {
        self.suggesting
            && self.name.focused
            && !self.name.text.is_empty()
            && !self.suggestions.is_empty()
            && !self.menu
            && self.choice_menu.is_none()
    }

    /// The row the panel fills, once the keyboard has moved through it. No row is filled while
    /// the panel first shows, so a plain Return is still the dialog's.
    pub fn suggestion_highlight(&self) -> Option<usize> {
        (self.suggestion_moved && self.suggestions_open()).then_some(self.suggestion_at)
    }

    /// Stops completion without changing the text: the field went back to mirroring the rows,
    /// or the name it took is now the answer itself.
    pub(super) fn stop_suggesting(&mut self) {
        self.suggesting = false;
        self.suggestions.clear();
        self.suggested_for.clear();
        self.suggestion_at = 0;
        self.suggestion_moved = false;
    }

    /// Puts a completed name in the field, the caret after it. A file's name is the name; a
    /// folder's keeps the panel open for the names inside it, as a shell's completion does.
    pub(super) fn complete_to(&mut self, suggestion: &Suggestion) {
        let focused = self.name.focused;
        self.name = TextEdit::new(suggestion.text.clone());
        self.name.focused = focused;
        let end = self.name.text.len();
        self.name.set_selection(end, end);
        self.typed = true;
        self.name_bytes = None;
        self.confirm = None;
        self.suggesting = suggestion.dir;
        self.suggestion_at = 0;
        self.suggestion_moved = false;
        self.suggested_for.clear();
    }

    /// Whether the title still has to be set: the one the request named, else the mode's.
    fn needs_title(&mut self) -> Option<String> {
        if self.titled {
            return None;
        }
        self.titled = true;
        Some(
            self.title
                .clone()
                .unwrap_or_else(|| self.mode.title().to_owned()),
        )
    }
}

#[cfg(test)]
mod filter_tests {
    use super::{Filter, glob_matches};

    fn matches_glob_list(globs: &[String], name: &str) -> bool {
        globs.iter().any(|glob| glob_matches(glob, name))
    }

    #[test]
    fn simple_suffix_filters_match_exactly_like_their_globs() {
        let filters = vec![
            vec![
                "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.svg", "*.bmp", "*.tif", "*.tiff",
                "*.avif", "*.heic", "*.ico", "*.xcf", "*.psd",
            ],
            vec!["*.tar.gz", "*.PDF"],
            vec!["*"],
            vec!["*.txt", "*"],
            vec!["*]"],
            vec!["*.verylongextension"],
            vec!["*.café", "*.txt"],
            vec!["*.t?t", "*.[tT][xX][tT]", "README"],
        ];
        let names = [
            "report.PDF",
            "backup.tar.gz",
            "file.txt",
            "FILE.TXT",
            "photo.png",
            "photo.PNG",
            ".png",
            "photo.png~",
            "photo.jpeg.txt",
            "photo.HEIC",
            "café.txt",
            "CAFÉ.TXT",
            "数据.png",
            "weird]",
            "README",
            "readme",
            "anything at all",
            "",
            "foo.verylongextension",
        ];
        for globs in &filters {
            let globs: Vec<String> = globs.iter().map(|glob| (*glob).to_owned()).collect();
            let filter = Filter::new("Test", globs.clone());
            for name in names {
                assert_eq!(
                    filter.matches_name(name),
                    matches_glob_list(&globs, name),
                    "globs {globs:?} name {name:?}"
                );
            }
        }
    }

    #[test]
    fn an_empty_filter_matches_everything_and_a_mutated_glob_list_falls_back() {
        let mut filter = Filter::new("Empty", Vec::new());
        assert!(filter.matches_name("anything"));
        filter.globs.push("*.txt".to_owned());
        assert_eq!(
            filter.matches_name("notes.txt"),
            glob_matches("*.txt", "notes.txt")
        );
        assert!(!filter.matches_name("notes.md"));
    }
}
