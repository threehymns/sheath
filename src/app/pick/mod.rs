//! The `--pick` mode: the browser as a file picker, for scripts and the portal backend.
//!
//! A picker is the ordinary browser with three differences: it writes no state files, it changes
//! nothing on disk, and closing it prints the choice and ends the process. That is what the
//! `FileChooser` backend in `crates/portal` runs for every request.
//!
//! ```text
//! sheath --pick [--pick=MODE] [--multiple] [--print0] [--name NAME]
//!              [--filter LABEL:GLOB,GLOB] [--in DIR]
//! ```
//!
//! `MODE` is `open` (the default), `save` or `folder`. Chosen paths go to stdout, one per line
//! (`--print0` ends them with NULs instead). The exit status says how it went: `0` chose
//! something, `1` was cancelled, `2` could not run at all.
//!
//! Every mode carries a name-or-path field in the footer, as the desktop dialogs do: a bare name
//! is looked for in the folder on screen and a path may point anywhere. `open` enters a folder
//! the field names and answers a file; `save` answers the name's path; `folder` answers the
//! folder the field names, or the one on screen. A set of rows has no single name, so the field
//! says how many it holds instead.

use crate::app::{App, Entry};
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};

mod cli;

// The command line and the name helpers keep the paths callers already import.
use cli::expand;
pub use cli::{glob_matches, parse, save_name};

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

/// What the command line asked for.
#[derive(Clone, Debug)]
pub struct Request {
    pub mode: Mode,
    pub multiple: bool,
    pub print0: bool,
    /// The name the Save field starts with.
    pub name: String,
    pub filters: Vec<Filter>,
    pub start: Option<PathBuf>,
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
    /// Whether the filter sheet is open over the rows.
    pub menu: bool,
    pub name: TextEdit,
    /// The name the footer last wrote from the selection: text that still matches it is the
    /// mirror's, and anything else was typed by hand and is left alone.
    mirror: String,
    pub ask: Option<Ask>,
    // Whether the window title has been set to the mode's; `AppSpec` only carries a fixed one.
    titled: bool,
}

impl Pick {
    pub fn new(request: &Request) -> Pick {
        let mut name = TextEdit::new(request.name.clone());
        if !name.text.is_empty() {
            name.set_selection(0, name.text.len());
        }
        Pick {
            mode: request.mode,
            multiple: request.multiple,
            print0: request.print0,
            filters: request.filters.clone(),
            filter: 0,
            menu: false,
            name,
            mirror: String::new(),
            ask: None,
            titled: false,
        }
    }

    /// The filter the dropdown shows, when the request named any.
    pub fn filter(&self) -> Option<&Filter> {
        self.filters.get(self.filter)
    }

    /// Whether the title still has to be set for this mode.
    fn needs_title(&mut self) -> Option<&'static str> {
        if self.titled {
            return None;
        }
        self.titled = true;
        Some(self.mode.title())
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

    /// The rows a choice would return: selected, visible, and passing the filter.
    fn pick_selection(&self) -> Vec<PathBuf> {
        if !self.pick.as_ref().is_some_and(|pick| pick.multiple) {
            return self
                .selected_entry()
                .filter(|entry| !entry.is_dir && self.pick_matches(entry))
                .map(|entry| entry.path.clone())
                .into_iter()
                .collect();
        }
        self.selected_ids()
            .iter()
            .filter_map(|id| self.entries.iter().find(|entry| &entry.id == id))
            .filter(|entry| !entry.is_dir && self.pick_matches(entry))
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The name the footer mirrors: the single row chosen, when it is one the mode can answer
    /// with. A set of rows has no one name, so the field goes empty and the button's count
    /// speaks for them.
    fn pick_mirror_name(&self) -> String {
        let Some(pick) = &self.pick else {
            return String::new();
        };
        let ids = self.selected_ids();
        let [id] = ids.as_slice() else {
            return String::new();
        };
        let Some(entry) = self.entries.iter().find(|entry| &entry.id == id) else {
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

    /// How many rows of each kind the answer would take: the files the filter allows, and the
    /// folders, which a picker only steps into. More than one row has no single name, so the
    /// footer's field counts them instead.
    pub fn pick_set(&self) -> Option<(usize, usize)> {
        let pick = self.pick.as_ref()?;
        // A name typed by hand is what the field shows, and nothing else belongs beside it.
        if pick.name.text != pick.mirror {
            return None;
        }
        let (mut files, mut folders) = (0, 0);
        for id in self.selected_ids() {
            let Some(entry) = self.entries.iter().find(|entry| entry.id == id) else {
                continue;
            };
            if entry.is_dir {
                folders += 1;
            } else if self.pick_matches(entry) {
                files += 1;
            }
        }
        (files + folders > 1).then_some((files, folders))
    }

    /// Shows the chosen row's name in the footer's field, the way the desktop dialogs do, and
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
        pick.name = TextEdit::new(pick.mirror.clone());
        pick.name.set_selection(0, pick.name.text.len());
        true
    }

    /// The path the footer's field names, resolved against the folder on screen. `~` expands as
    /// it does elsewhere in the app, and a bare name is looked for here first.
    fn pick_typed(&self) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        let text = pick.name.text.trim();
        if text.is_empty() {
            return None;
        }
        let path = expand(text);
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
        let typed = pick.name.text.trim();
        let named = self.pick_typed();
        match pick.mode {
            // The folder on screen, unless the field names another one.
            Mode::Folder => named
                .filter(|path| crate::vfs::is_dir(path))
                .map(|path| vec![path])
                .unwrap_or_else(|| vec![self.cwd.clone()]),
            Mode::Save => {
                let name = save_name(&pick.name.text, pick.filter());
                if name.is_empty() {
                    Vec::new()
                } else {
                    vec![self.cwd.join(name)]
                }
            }
            // A name or path typed in the field is the choice, as a row clicked in the list is.
            // The mirror's own text is no typing: there the selection is still the answer.
            Mode::Open if !typed.is_empty() && pick.name.text != pick.mirror => named
                .filter(|path| crate::vfs::is_file(path))
                .filter(|path| self.pick_typed_matches(path))
                .map(|path| vec![path])
                .unwrap_or_default(),
            Mode::Open => self.pick_selection(),
        }
    }

    /// Accepts the picker's choice. A folder the field names, or one focused in `open` mode, is
    /// stepped into the way a double click opens it, since a file dialog cannot return one.
    fn pick_accept(&mut self, tx: &mut Tx) {
        let paths = self.pick_answer();
        if paths.is_empty() {
            if let Some(path) = self.pick_folder_to_enter() {
                self.navigate(path);
            }
            return;
        }
        self.finish_pick(&paths, CHOSE, tx);
    }

    /// The folder an empty answer steps into: the one the field names, when the answer is empty
    /// because that name is a folder, otherwise the focused row.
    fn pick_folder_to_enter(&self) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        if !pick.name.text.trim().is_empty() {
            return self.pick_typed().filter(|path| crate::vfs::is_dir(path));
        }
        if pick.mode != Mode::Open {
            return None;
        }
        self.selected_entry()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
    }

    /// Closes a picker that chose nothing.
    fn pick_cancel(&mut self, tx: &mut Tx) {
        if self.pick.is_some() {
            self.finish_pick(&[], CANCELLED, tx);
        }
    }

    fn finish_pick(&mut self, paths: &[PathBuf], status: i32, tx: &mut Tx) {
        let print0 = self.pick.as_ref().is_some_and(|pick| pick.print0);
        if print_paths(paths, print0).is_err() {
            STATUS.store(FAILED, Ordering::Relaxed);
        } else {
            STATUS.store(status, Ordering::Relaxed);
        }
        tx.close_window();
    }

    /// The picker's whole key handling: Escape cancels, Return accepts, and the list keys still
    /// move the selection. Every other command is left out, because a picker changes nothing.
    pub fn pick_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        // The filter sheet takes the first key: Escape closes it before it cancels the dialog.
        if pick.menu {
            pick.menu = false;
            return true;
        }
        match event.key {
            Key::Escape if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                pick.ask = Some(Ask::Cancel);
                true
            }
            Key::Enter if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                pick.ask = Some(Ask::Accept);
                true
            }
            Key::Backspace if !event.mods.cmd && !event.mods.ctrl && !event.mods.alt => {
                self.up();
                true
            }
            _ => crate::app::list_key(self, event, tx),
        }
    }

    /// Asks the picker to accept, for a button press or a double click.
    pub fn ask_accept(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Accept);
        }
    }

    /// The Save field's text, for the footer's input.
    pub fn pick_name(&mut self) -> &mut TextEdit {
        &mut self.pick.as_mut().expect("a picker field").name
    }

    pub fn toggle_pick_menu(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.menu = !pick.menu;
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
            pick.menu = false;
        }
    }

    /// Asks the picker to cancel, for the Cancel button.
    pub fn ask_cancel(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.ask = Some(Ask::Cancel);
        }
    }

    /// Sets the picker's title once, and carries out what a handler asked for.
    pub(crate) fn land_pick(&mut self, tx: &mut Tx) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if let Some(title) = pick.needs_title() {
            tx.set_title(title);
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

/// Writes the chosen paths, one per line, or NUL-separated for a consumer that takes `--print0`.
#[cfg(not(target_arch = "wasm32"))]
fn print_paths(paths: &[PathBuf], print0: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for path in paths {
        out.write_all(path.as_os_str().as_encoded_bytes())?;
        out.write_all(if print0 { b"\0" } else { b"\n" })?;
    }
    out.flush()
}

#[cfg(target_arch = "wasm32")]
fn print_paths(_paths: &[PathBuf], _print0: bool) -> std::io::Result<()> {
    Ok(())
}
