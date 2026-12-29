//! The names the footer's field completes to as its user types a name or a path: the folder each
//! typed directory part points into, the entries whose names begin with its last part, and the
//! text taking one puts in the field.

use super::{CachedName, Filter, ListingCache, Mode, Suggestion};
use crate::app::App;
use crate::app::scan::starts_with_folded;
use crate::vfs;
use std::path::Path;

/// How many names the panel shows. A folder can hold thousands; completion is a shortlist, not
/// the list itself.
const LIMIT: usize = 8;

impl App {
    /// Starts completing the field: a typed key asks for the names that fit. The text the list
    /// was built for is kept: the sync compares it with the field's text, the folder and the
    /// hidden setting, and that comparison alone decides when a rebuild is due, so a key that
    /// leaves the text standing rebuilds nothing.
    pub(crate) fn begin_pick_suggestions(&mut self) {
        if let Some(pick) = &mut self.pick
            && pick.name.focused
        {
            pick.suggesting = true;
            pick.suggestion_moved = false;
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

    /// Rebuilds the list when the field's text or the folder on screen changed. The folder
    /// behind the list is read only when it changes, not every frame, and never while a sheet
    /// covers the field.
    pub(crate) fn sync_pick_suggestions(&mut self) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if !pick.name.focused {
            pick.suggesting = false;
        }
        if !pick.suggesting || pick.menu || pick.choice_menu.is_some() {
            let stale = !pick.suggestions.is_empty() || pick.suggestion_at != 0;
            pick.stop_suggesting();
            return stale;
        }
        // Compare before cloning: the common frame types nothing, and the field already
        // matches the list it was built for.
        if pick.suggested_for == pick.name.text
            && pick.suggested_in == self.cwd
            && pick.suggested_hidden == self.show_hidden
        {
            return false;
        }
        let text = pick.name.text.clone();
        let list = suggestions(
            &self.cwd,
            &text,
            pick.mode,
            &pick.filters,
            pick.filter,
            self.show_hidden,
            &mut pick.cached_listing,
        );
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
    filters: &[Filter],
    filter_at: usize,
    show_hidden: bool,
    cache: &mut ListingCache,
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
    let Ok(meta) = vfs::metadata(&dir) else {
        return Vec::new();
    };
    if !meta.is_dir() {
        return Vec::new();
    }
    // The folder is read only when it is not the one the cache holds, or changed since: every
    // other keystroke filters the names already read, matching and sorting them in memory.
    // The browser build never caches: its folder timestamps stay constant (seeded at the epoch,
    // and mutations never stamp the parent), and `read_dir` on a shared or repository folder
    // that has not listed yet answers Ok(empty) pending the async listing, so keying on that
    // timestamp would poison the cache with an empty listing for the picker's lifetime. There
    // every keystroke reads the folder afresh into memory and nothing is stored. A folder
    // whose timestamp cannot be read is likewise never a hit: `None` would equal a cached
    // `None` forever and never invalidate.
    #[cfg(not(target_arch = "wasm32"))]
    let mtime = meta.modified().ok();
    #[cfg(target_arch = "wasm32")]
    let cache_hit = false;
    #[cfg(not(target_arch = "wasm32"))]
    let cache_hit = mtime.is_some() && cache.dir == dir && cache.mtime == mtime;
    #[allow(unused_mut)]
    let mut fetched: Option<Vec<CachedName>> = None;
    if !cache_hit {
        let Ok(entries) = vfs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries.flatten() {
            // A name the field cannot spell is no name it can take: the lossy text would point
            // at a file the folder does not hold.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // Borrowed: the browser build's `FileType` is not `Copy`, and both checks need it.
            let kind = entry.file_type().ok();
            let folder = kind.as_ref().is_some_and(|kind| kind.is_dir());
            let link = kind.as_ref().is_some_and(|kind| kind.is_symlink());
            let lower = name.to_lowercase();
            names.push(CachedName {
                name,
                lower,
                dir: folder,
                link,
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            cache.dir = dir.clone();
            cache.mtime = mtime;
            cache.names = names;
        }
        #[cfg(target_arch = "wasm32")]
        {
            fetched = Some(names);
        }
    }
    let listed: &[CachedName] = match &fetched {
        Some(fetched) => fetched,
        None => &cache.names,
    };
    let base_folded = base.to_lowercase();
    let filter = filters.get(filter_at);
    // Keep only the best eight candidates and their cached names: the sort key is the folder
    // flag, the typed-case match, the lowercase name, and the folder listing order for ties.
    // Building a Suggestion per match only to discard all but eight made every keystroke pay
    // for two heap strings per matching name on top of the full sort.
    let mut winners: Vec<Candidate<'_>> = Vec::with_capacity(LIMIT);
    for (index, cached) in listed.iter().enumerate() {
        let name = &cached.name;
        if name.as_str() == base {
            continue;
        }
        // Matching comes before the stat: most names in a folder fail it, and a completion
        // costs nothing for the ones that cannot fit.
        let starts = name.starts_with(base);
        if !starts && !starts_with_folded(name, &base_folded) {
            continue;
        }
        if !show_hidden && name.starts_with('.') && !base.starts_with('.') {
            continue;
        }
        let is_dir = cached.dir || (cached.link && vfs::is_dir(&dir.join(name.as_str())));
        if !mode_takes(mode, filter, name, is_dir) {
            continue;
        }
        let candidate = Candidate {
            dir: is_dir,
            starts,
            index,
            cached,
        };
        if winners.len() == LIMIT && !precedes(&candidate, &winners[LIMIT - 1]) {
            continue;
        }
        let at = winners.partition_point(|held| !precedes(&candidate, held));
        winners.insert(at, candidate);
        if winners.len() > LIMIT {
            winners.pop();
        }
    }
    winners
        .into_iter()
        .map(|winner| {
            let name = &winner.cached.name;
            Suggestion {
                text: completed_text(dir_text, name, winner.dir, sep),
                name: name.clone(),
                dir: winner.dir,
            }
        })
        .collect()
}

/// One completion still in the running, borrowing its cached name until the final eight are
/// known. `index` keeps equal keys in their folder listing order, as the stable full sort did.
struct Candidate<'a> {
    dir: bool,
    starts: bool,
    index: usize,
    cached: &'a CachedName,
}

fn precedes(a: &Candidate<'_>, b: &Candidate<'_>) -> bool {
    (!a.dir, !a.starts, a.cached.lower.as_str(), a.index).cmp(&(
        !b.dir,
        !b.starts,
        b.cached.lower.as_str(),
        b.index,
    )) == std::cmp::Ordering::Less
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
        Mode::Open => filter.is_none_or(|filter| filter.matches_name(name)),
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

#[cfg(test)]
#[path = "suggest_tests.rs"]
mod tests;
