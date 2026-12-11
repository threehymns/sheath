//! The names the footer's field completes to as its user types a name or a path: the folder each
//! typed directory part points into, the entries whose names begin with its last part, and the
//! text taking one puts in the field.

use super::{Filter, Mode, Suggestion};
use crate::app::App;
use crate::vfs;
use std::path::Path;

/// How many names the panel shows. A folder can hold thousands; completion is a shortlist, not
/// the list itself.
const LIMIT: usize = 8;

impl App {
    /// Starts completing the field: a typed key asks for the names that fit.
    pub(crate) fn begin_pick_suggestions(&mut self) {
        if let Some(pick) = &mut self.pick
            && pick.name.focused
        {
            pick.suggesting = true;
            pick.suggestion_moved = false;
            pick.suggested_for.clear();
        }
    }

    /// Hides the completion panel without touching the text. True when it was showing, so Escape
    /// can spend itself on the panel before it reaches the replace question or the dialog.
    pub(crate) fn close_pick_suggestions(&mut self) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        let showing = pick.suggestions_open();
        pick.stop_suggesting();
        showing
    }

    /// Takes a completion: the one at `at` for a press, or the keyboard's row. A folder leaves
    /// the panel up for what is inside it; a file's panel closes.
    pub(crate) fn complete_pick_suggestion(&mut self, at: Option<usize>) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        let at = at.unwrap_or(pick.suggestion_at);
        let Some(suggestion) = pick.suggestions.get(at).cloned() else {
            return false;
        };
        pick.complete_to(&suggestion);
        true
    }

    /// Takes a completion a press landed on, and gives the field the keyboard back: a button
    /// takes focus with the press, and the letters after it must be the name's.
    pub(crate) fn choose_pick_suggestion(&mut self, at: usize) {
        if self.complete_pick_suggestion(Some(at))
            && let Some(pick) = &mut self.pick
        {
            pick.name.focused = true;
        }
    }

    /// Rebuilds the list when the field's text or the folder on screen changed. The folder is
    /// read only then, not every frame, and never while a sheet covers the field.
    pub(crate) fn sync_pick_suggestions(&mut self) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if !pick.name.focused {
            pick.suggesting = false;
        }
        // A replace question is over the footer's own line, where the panel floats: the panel
        // goes away for it rather than drawing under a question it cannot answer.
        if !pick.suggesting || pick.menu || pick.choice_menu.is_some() || pick.confirm.is_some() {
            let stale = !pick.suggestions.is_empty() || pick.suggestion_at != 0;
            pick.stop_suggesting();
            return stale;
        }
        let text = pick.name.text.clone();
        if pick.suggested_for == text
            && pick.suggested_in == self.cwd
            && pick.suggested_hidden == self.show_hidden
        {
            return false;
        }
        let list = suggestions(&self.cwd, &text, pick.mode, pick.filter(), self.show_hidden);
        let changed = list != pick.suggestions;
        pick.suggestions = list;
        pick.suggested_for = text;
        pick.suggested_in = self.cwd.clone();
        pick.suggested_hidden = self.show_hidden;
        pick.suggestion_at = 0;
        pick.suggestion_moved = false;
        changed
    }
}

/// The completions `text` has in `cwd`: split at its last separator, the directory part resolves
/// wherever it names (`~`, an absolute path, a folder below this one) and the base part filters
/// the names there. An exact name is no completion of itself, so a finished path leaves no panel
/// over the buttons.
fn suggestions(
    cwd: &Path,
    text: &str,
    mode: Mode,
    filter: Option<&Filter>,
    show_hidden: bool,
) -> Vec<Suggestion> {
    if text.is_empty() {
        return Vec::new();
    }
    // A lone `~`, `.` or `..` names a folder rather than asking what is inside one; completing
    // it to `~/` or `./` is what puts the contents next. `~` keeps a slash because that is the
    // one spelling `expand` knows.
    let sep = separator(text);
    if text == "~" {
        return vec![Suggestion {
            text: "~/".to_owned(),
            name: "~".to_owned(),
            dir: true,
        }];
    }
    if text == "." || text == ".." {
        return vec![Suggestion {
            text: format!("{text}{sep}"),
            name: text.to_owned(),
            dir: true,
        }];
    }
    let (dir_text, base) = split(text);
    let dir = super::name::typed_path(cwd, dir_text);
    if !vfs::is_dir(&dir) {
        return Vec::new();
    }
    let Ok(entries) = vfs::read_dir(&dir) else {
        return Vec::new();
    };
    let base_folded = base.to_lowercase();
    // Each name beside whether it matched the typed text exactly. One list keeps the sort keys
    // together, so a folder that only matched when case is ignored still leads a file that did.
    let mut list: Vec<(bool, Suggestion)> = Vec::new();
    for entry in entries.flatten() {
        // A name the field cannot spell is no name it can take: the lossy text would point at
        // a file the folder does not hold.
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name == base {
            continue;
        }
        // Matching comes before the stat: most names in a folder fail it, and a completion
        // costs nothing for the ones that cannot fit.
        let starts = name.starts_with(base);
        if !starts && !name.to_lowercase().starts_with(&base_folded) {
            continue;
        }
        if !show_hidden && name.starts_with('.') && !base.starts_with('.') {
            continue;
        }
        let kind = entry.file_type().ok();
        let is_dir = kind.is_some_and(|kind| kind.is_dir())
            || (kind.is_some_and(|kind| kind.is_symlink()) && vfs::is_dir(&entry.path()));
        if !mode_takes(mode, filter, &name, is_dir) {
            continue;
        }
        let suggestion = Suggestion {
            text: completed_text(dir_text, &name, is_dir, sep),
            name,
            dir: is_dir,
        };
        list.push((starts, suggestion));
    }
    sort(&mut list);
    list.truncate(LIMIT);
    list.into_iter().map(|(_, suggestion)| suggestion).collect()
}

/// A name the mode answers with. Folders always complete so a picker can be navigated, and a Save
/// completes every file because the file it names may be one already there. An Open is the one
/// mode whose filter decides: a name it draws faint is no name it can answer.
fn mode_takes(mode: Mode, filter: Option<&Filter>, name: &str, is_dir: bool) -> bool {
    if is_dir {
        return true;
    }
    match mode {
        Mode::Folder => false,
        Mode::Save => true,
        Mode::Open => filter.is_none_or(|filter| {
            filter.globs.is_empty()
                || filter
                    .globs
                    .iter()
                    .any(|glob| super::glob_matches(glob, name))
        }),
    }
}

/// The field text split into its directory part (separator included) and the name part a
/// completion replaces. A path with no separator has no directory part.
fn split(text: &str) -> (&str, &str) {
    match text
        .char_indices()
        .rev()
        .find(|(_, c)| std::path::is_separator(*c))
    {
        Some((at, sep)) => text.split_at(at + sep.len_utf8()),
        None => ("", text),
    }
}

/// The separator a completed folder's text ends with, kept as the user typed it.
fn separator(text: &str) -> char {
    text.chars()
        .rev()
        .find(|c| std::path::is_separator(*c))
        .unwrap_or(std::path::MAIN_SEPARATOR)
}

/// The text taking a name puts in the field: the typed directory part, the name, and a folder's
/// separator. The typed part keeps a `~` or a relative prefix rather than the path it resolved to.
fn completed_text(dir_text: &str, name: &str, is_dir: bool, sep: char) -> String {
    let mut text = String::with_capacity(dir_text.len() + name.len() + 1);
    text.push_str(dir_text);
    text.push_str(name);
    if is_dir {
        text.push(sep);
    }
    text
}

/// Folders first, then the names that matched exactly before the ones that matched only when
/// case is ignored, then by name without case; a tie keeps the read's own order. The sort keys
/// are lowered once rather than once per comparison.
fn sort(list: &mut [(bool, Suggestion)]) {
    list.sort_by_cached_key(|(exact, s)| (!s.dir, !*exact, s.name.to_lowercase()));
}
