//! The `--pick` mode: the browser as a file picker, for scripts and the portal backend.
//!
//! A picker is the ordinary browser with three differences: it writes no state files, it changes
//! nothing on disk, and closing it prints the choice and ends the process. That is what the
//! `FileChooser` backend in `crates/portal` runs for every request.
//!
//! ```text
//! sheath --pick [--pick=MODE] [--multiple] [--non-modal] [--print0] [--name NAME]
//!              [--filter LABEL:GLOB,GLOB] [--choice-encoded ID:LABEL:VALUE,...]
//!              [--filter-current N] [--filter-out PATH] [--accept-label LABEL]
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
//! separated by commas.

use crate::app::{App, Entry};
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

mod answer;
mod cli;

// The command line and the name helpers keep the paths callers already import.
use cli::expand;
pub use cli::{glob_matches, parse, save_name};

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
            classify(&std::env::args().skip(1).collect::<Vec<String>>())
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
///
/// Rune reads its developer flags from the same command line, wherever they appear, and takes a
/// `--help` in a value's place as its own: a dialog titled `--help` would print Rune's help and
/// end the process before the picker ran. Splitting the two apart first keeps every picker value
/// with the option that named it, and Rune is handed the rest through `App::args`.
pub fn command_line() -> &'static [String] {
    &reading().picker
}

/// The arguments Rune reads: the command line without the picker's own.
pub fn rune_args() -> &'static [String] {
    &reading().rune
}

/// The first `--flag` on the process command line that neither the picker nor Rune reads, so a
/// misspelt option is refused rather than reaching Rune's unused extras.
pub(crate) fn unknown_flag() -> Option<&'static str> {
    reading().unknown.as_deref()
}

/// The picker request the command line asks for, when it asks for one.
pub fn request() -> Option<Request> {
    parse(command_line()).ok().flatten()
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
fn picker_option(name: &str) -> bool {
    matches!(name, "--multiple" | "--non-modal" | "--print0") || picker_value(name)
}

/// Whether the picker option `name` reads the word after it, as `cli::parse` reads them. A value
/// is the picker's even when it is spelled like one of Rune's flags: a dialog titled `--help`
/// is a dialog titled `--help`.
fn picker_value(name: &str) -> bool {
    matches!(
        name,
        "--name"
            | "--in"
            | "--in-encoded"
            | "--filter"
            | "--filter-encoded"
            | "--choice-encoded"
            | "--filter-current"
            | "--filter-out"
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
    /// A name in the folder on screen; nothing is created.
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
    /// The name the footer last wrote from the selection: text that still matches it is the
    /// mirror's, and anything else was typed by hand and is left alone.
    mirror: String,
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
        let filter = request
            .filter_current
            .unwrap_or(0)
            .min(request.filters.len());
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
            mirror: String::new(),
            ask: None,
            title: request.title.clone(),
            parent_window: request.parent_window.clone(),
            choices: request.choices.iter().map(PickChoice::new).collect(),
            choice_menu: None,
            choice_at: 0,
            titled: false,
        }
    }

    /// The filter the dropdown shows, when the request named any.
    pub fn filter(&self) -> Option<&Filter> {
        self.filters.get(self.filter)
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

impl App {
    /// Whether a row passes the picker's filter. Folders always do, so a picker can be navigated.
    pub fn pick_matches(&self, entry: &Entry) -> bool {
        let Some(pick) = &self.pick else {
            return true;
        };
        if entry.is_dir {
            return true;
        }
        let Some(filter) = pick.filter() else {
            return true;
        };
        filter.globs.is_empty()
            || filter
                .globs
                .iter()
                .any(|glob| glob_matches(glob, &entry.name))
    }

    /// The files a choice would return: selected, visible, and passing the filter.
    fn pick_selection(&self) -> Vec<PathBuf> {
        if !self.pick.as_ref().is_some_and(|pick| pick.multiple) {
            return self
                .selected_entry()
                .filter(|entry| !entry.is_dir && self.pick_matches(entry))
                .map(|entry| entry.path.clone())
                .into_iter()
                .collect();
        }
        // The rows are already in display order, so walking them once says which ones are
        // chosen without looking every chosen id up in the whole listing again.
        self.listing
            .selected_rows()
            .filter(|entry| !entry.is_dir && self.pick_matches(entry))
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The folders chosen in a `folder` request that accepts several: the selected rows that are
    /// folders, in the list's order.
    fn pick_folders(&self) -> Vec<PathBuf> {
        self.listing
            .selected_rows()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The names the footer mirrors: every name the choice would return, in the list's order
    /// and joined with commas, or the one row a click chose. Only `open` answers a set, so only
    /// there does the field ever hold a list.
    fn pick_mirror_name(&self) -> String {
        let Some(pick) = &self.pick else {
            return String::new();
        };
        // `open` lists the files it would answer with, and so does a `folder` request that
        // answers several folders; every other mode names the one row it chose.
        if pick.mode == Mode::Open || (pick.mode == Mode::Folder && pick.multiple) {
            let paths = if pick.mode == Mode::Folder {
                self.pick_folders()
            } else {
                self.pick_selection()
            };
            let names: Vec<String> = paths
                .iter()
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            if !names.is_empty() {
                return names.join(", ");
            }
        }
        let ids = self.selected_ids();
        let [id] = ids.as_slice() else {
            return String::new();
        };
        let Some(entry) = self.listing.find(id) else {
            return String::new();
        };
        let fits = match pick.mode {
            Mode::Open => true,
            Mode::Save => !entry.is_dir,
            Mode::Folder => entry.is_dir,
        };
        if fits {
            entry.name.clone()
        } else {
            String::new()
        }
    }

    /// Shows the names of the rows chosen in the footer's field, the way the desktop dialogs do, and
    /// stops the moment the field holds anything else: from the first keystroke it is the user's.
    pub(crate) fn sync_pick_name(&mut self) -> bool {
        let name = self.pick_mirror_name();
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if pick.name.text != pick.mirror {
            return false;
        }
        pick.mirror = name;
        if pick.name.text == pick.mirror {
            return false;
        }
        // A new edit keeps the keyboard only if the old one had it: replacing the text must not
        // take focus back from the list a click just gave it.
        let focused = pick.name.focused;
        pick.name = TextEdit::new(pick.mirror.clone());
        pick.name.focused = focused;
        pick.name.set_selection(0, pick.name.text.len());
        true
    }

    /// The path the footer's field names, resolved against the folder on screen. `~` expands as
    /// it does elsewhere in the app, and a bare name is looked for here first.
    fn pick_typed(&self) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        // Only spaces name nothing here; any other text is the path itself, spaces and all,
        // because a folder's name may begin or end with one.
        if pick.name.text.trim().is_empty() {
            return None;
        }
        let path = expand(&pick.name.text);
        let path = if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        };
        crate::vfs::exists(&path).then_some(path)
    }

    /// Whether a path the field names passes the filter. The dropdown's globs apply to a name
    /// typed as much as to a row clicked, so a faint file cannot be smuggled in by spelling it.
    fn pick_typed_matches(&self, path: &Path) -> bool {
        let Some(pick) = &self.pick else {
            return true;
        };
        let Some(filter) = pick.filter() else {
            return true;
        };
        if filter.globs.is_empty() {
            return true;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        filter.globs.iter().any(|glob| glob_matches(glob, &name))
    }

    /// The paths an accept would print right now. The footer's count and its disabled state read
    /// this, so the button can neither promise a choice nor accept one the answer does not hold.
    pub fn pick_answer(&self) -> Vec<PathBuf> {
        let Some(pick) = &self.pick else {
            return Vec::new();
        };
        let blank = pick.name.text.trim().is_empty();
        let named = self.pick_typed();
        match pick.mode {
            // The rows chosen while the field still mirrors them, a folder the field names itself,
            // or the folder on screen when neither says anything.
            Mode::Folder => {
                if pick.name.text == pick.mirror {
                    let folders = if pick.multiple {
                        self.pick_folders()
                    } else {
                        // The row's own path, not the text: a name with spaces around it, or
                        // bytes that are not UTF-8, does not survive a trip through the field.
                        self.selected_entry()
                            .filter(|entry| entry.is_dir)
                            .map(|entry| vec![entry.path.clone()])
                            .unwrap_or_default()
                    };
                    if !folders.is_empty() {
                        return folders;
                    }
                }
                named
                    .filter(|path| crate::vfs::is_dir(path))
                    .map(|path| vec![path])
                    .unwrap_or_else(|| vec![self.cwd.clone()])
            }
            Mode::Save => {
                // A folder the field names is entered, not saved over: an extension a filter
                // would add must not turn `alpha` into `alpha.pdf` before the folder is seen.
                let path = expand(&pick.name.text);
                let path = if path.is_absolute() {
                    path
                } else {
                    self.cwd.join(path)
                };
                if !blank && crate::vfs::is_dir(&path) {
                    return Vec::new();
                }
                let name = save_name(&pick.name.text, pick.filter());
                if name.is_empty() {
                    return Vec::new();
                }
                let path = expand(&name);
                let path = if path.is_absolute() {
                    path
                } else {
                    self.cwd.join(path)
                };
                // A Save names a file in a folder that is already there. A path below a folder
                // that is not there is one the program that asked could never create.
                let folder = path.parent().is_some_and(crate::vfs::is_dir);
                if folder && !crate::vfs::is_dir(&path) {
                    vec![path]
                } else {
                    Vec::new()
                }
            }
            // A name or path typed in the field is the choice, as a row clicked in the list is.
            // The mirror's own text is no typing: there the selection is still the answer.
            Mode::Open if !blank && pick.name.text != pick.mirror => named
                .filter(|path| crate::vfs::is_file(path))
                .filter(|path| self.pick_typed_matches(path))
                .map(|path| vec![path])
                .unwrap_or_default(),
            Mode::Open => self.pick_selection(),
        }
    }

    /// The picker's whole key handling: Escape cancels, Return accepts, and the list keys still
    /// move the selection. Every other command is left out, because a picker changes nothing.
    pub fn pick_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.pick.is_none() {
            return false;
        }
        // A sheet takes the first keys: Escape closes the one on screen before it cancels the
        // dialog. Only one of the two sheets is ever open.
        if self.pick_choice_key(event, tx) {
            return true;
        }
        if self.pick_menu_key(event, tx) {
            return true;
        }
        let pick = self.pick.as_mut().expect("a picker");
        match event.key {
            Key::Escape if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                pick.ask = Some(Ask::Cancel);
                pick.accept = None;
                true
            }
            Key::Enter if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                // A held Return is one press: the replacement question it opens must not be
                // answered by the repeat that follows it.
                if tx.key_repeat() {
                    return true;
                }
                pick.ask = Some(Ask::Accept);
                pick.accept = None;
                true
            }
            Key::Backspace if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                self.up();
                true
            }
            _ => crate::app::list_key(self, event, tx),
        }
    }

    /// The filter sheet's keys: Up and Down walk it, Return picks the row it is on and Escape
    /// closes it. Every other key is kept while it is open, so no chord reaches the rows under
    /// the scrim and none edits the name field behind it.
    pub fn pick_menu_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if !pick.menu {
            return false;
        }
        if event.mods.cmd || event.mods.ctrl || event.mods.alt {
            return false;
        }
        let last = pick.filters.len();
        match event.key {
            Key::Escape => pick.menu = false,
            Key::Up => pick.menu_at = pick.menu_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.menu_at = (pick.menu_at + 1).min(last),
            Key::Home => pick.menu_at = 0,
            Key::End => pick.menu_at = last,
            Key::Enter => {
                pick.filter = pick.menu_at;
                pick.menu = false;
            }
            _ => return true,
        }
        // The rows live in a scroll area, so a highlight past the edge is scrolled into view.
        let row = format!("pick-filter-{}", pick.menu_at);
        tx.scroll_into_view_in("pick-menu-scroll", row);
        true
    }

    /// The combo sheet's keys: Up and Down walk its values, Return picks the row it is on and
    /// Escape closes it. Every other key is kept while it is open, as the filter sheet does.
    pub fn pick_choice_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        let Some(index) = pick.choice_menu else {
            return false;
        };
        if event.mods.cmd || event.mods.ctrl || event.mods.alt {
            return false;
        }
        let last = pick
            .choices
            .get(index)
            .map(|choice| choice.choice.values.len())
            .unwrap_or(0)
            .saturating_sub(1);
        match event.key {
            Key::Escape => pick.choice_menu = None,
            Key::Up => pick.choice_at = pick.choice_at.saturating_sub(1),
            Key::Down | Key::Tab => pick.choice_at = (pick.choice_at + 1).min(last),
            Key::Home => pick.choice_at = 0,
            Key::End => pick.choice_at = last,
            Key::Enter => {
                if let Some(choice) = pick.choices.get_mut(index) {
                    choice.at = pick.choice_at;
                }
                pick.choice_menu = None;
            }
            _ => return true,
        }
        // The menu's rows live in a scroll area, so a highlight past the edge is scrolled in.
        let row = format!("pick-choice-{index}-{}", pick.choice_at);
        tx.scroll_into_view_in("pick-choice-scroll", row);
        true
    }

    /// Flips a check button; a combo is chosen from its sheet instead.
    pub fn toggle_pick_choice(&mut self, index: usize) {
        if let Some(choice) = self
            .pick
            .as_mut()
            .and_then(|pick| pick.choices.get_mut(index))
            && choice.choice.values.is_empty()
        {
            choice.at = 1 - choice.at.min(1);
        }
    }

    /// Opens the sheet that lists a combo's values, or closes it when it is already open.
    pub fn toggle_pick_choice_menu(&mut self, index: usize) {
        if let Some(pick) = &mut self.pick {
            // The two sheets are never open together: the footer has one row for each.
            pick.menu = false;
            pick.choice_menu = if pick.choice_menu == Some(index) {
                None
            } else {
                Some(index)
            };
            pick.choice_at = pick.choices.get(index).map(|choice| choice.at).unwrap_or(0);
        }
    }

    pub fn close_pick_choice_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.choice_menu = None;
        }
    }

    /// Picks one of a combo's values for the answer.
    pub fn choose_pick_choice_value(&mut self, index: usize, at: usize) {
        if let Some(pick) = &mut self.pick {
            if let Some(choice) = pick.choices.get_mut(index) {
                choice.at = at;
            }
            pick.choice_menu = None;
        }
    }

    /// Asks the picker to accept, for a button press or Enter: the field's answer is the choice.
    pub fn ask_accept(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Accept);
            pick.accept = None;
        }
    }

    /// Asks the picker to accept one file the user activated, even when the field holds a path
    /// typed before that press.
    pub fn ask_accept_path(&mut self, path: &Path) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Accept);
            pick.accept = Some(path.to_path_buf());
        }
    }

    /// A row click hands the footer's field back to the selection: the selection is the answer
    /// again, and a path typed before the click is spent.
    pub(crate) fn pick_adopt_selection(&mut self) {
        let Some(pick) = self.pick.as_ref() else {
            return;
        };
        // A `save` click on a folder, or a `folder` click on a file, has no name this mode could
        // put in the field, so the field keeps the text it held. `open` takes any row's name,
        // folder or not: Enter on it steps into the folder.
        if pick.mode != Mode::Open && self.pick_mirror_name().is_empty() {
            return;
        }
        if let Some(pick) = &mut self.pick {
            // Pretending the field still held the mirror makes `sync_pick_name` overwrite it
            // with the names the clicked rows answer with.
            pick.mirror = pick.name.text.clone();
            pick.accept = None;
        }
        self.sync_pick_name();
    }

    /// The window closed without a decision: that is a cancellation, and a choice or failure
    /// already recorded stands.
    pub(crate) fn pick_closed(&mut self) {
        if self.pick.is_some() {
            let _ = STATUS.compare_exchange(-1, CANCELLED, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    /// The Save field's text, for the footer's input.
    pub fn pick_name(&mut self) -> &mut TextEdit {
        &mut self.pick.as_mut().expect("a picker field").name
    }

    pub fn toggle_pick_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            // A combo's sheet gives way to the filter sheet, as the filter sheet does to it.
            pick.choice_menu = None;
            pick.menu = !pick.menu;
            pick.menu_at = pick.filter.min(pick.filters.len());
        }
    }

    pub fn close_pick_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.menu = false;
        }
    }

    pub fn choose_pick_filter(&mut self, index: usize) {
        if let Some(pick) = &mut self.pick {
            pick.filter = index;
            pick.menu_at = index.min(pick.filters.len());
            pick.menu = false;
        }
    }

    /// Asks the picker to cancel, for the Cancel button.
    pub fn ask_cancel(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Cancel);
            pick.accept = None;
        }
    }

    /// Sets the picker's title once, and carries out what a handler asked for.
    pub(crate) fn land_pick(&mut self, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if let Some(title) = pick.needs_title() {
            tx.set_title(&title);
            // A request that names the window that asked comes up centred. On Linux the window
            // is also mapped as that window's transient child, set up before the app runs; on
            // the other platforms the centre of the screen is the closest it can come to it.
            if pick.parent_window.is_some() {
                tx.center_window();
            }
        }
        match pick.ask.take() {
            Some(Ask::Accept) => {
                self.pick_accept(tx);
                true
            }
            Some(Ask::Cancel) => {
                self.pick_cancel(tx);
                true
            }
            None => false,
        }
    }
}
