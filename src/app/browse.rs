use crate::app::{App, Location};
use crate::rules::SortKey;
use crate::settings::Setting;
use rune_kit::SortDir;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use super::scan::{SEARCH_LIMIT, Scan, contains_folded, sort_rows};

use super::*;

impl App {
    /// Opens a folder, leaving an archive if one was showing. A place, a history step and a row
    /// that names a real folder all take this path.
    pub(super) fn enter(&mut self, path: PathBuf) {
        self.show(Location::Folder(path), None);
    }

    /// Shows a location and remembers the step, so Back returns to it.
    pub(super) fn push(&mut self, location: Location) {
        self.history.truncate(self.at + 1);
        self.history.push(location);
        self.at = self.history.len() - 1;
    }

    pub fn navigate(&mut self, path: PathBuf) {
        let location = Location::Folder(path);
        if self.location() == location {
            self.reload();
            return;
        }
        self.push(location.clone());
        self.show(location, None);
    }

    pub fn back(&mut self) {
        if self.at == 0 {
            return;
        }
        self.at -= 1;
        let location = self.history[self.at].clone();
        self.show(location, None);
    }

    pub fn forward(&mut self) {
        if self.at + 1 >= self.history.len() {
            return;
        }
        self.at += 1;
        let location = self.history[self.at].clone();
        self.show(location, None);
    }

    /// Up leaves an archive at its root, with the archive's own row chosen in the folder around
    /// it; inside an archive it climbs one folder.
    pub fn up(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let archived = self
                .archive
                .as_ref()
                .map(|archive| (archive.file.clone(), archive.parent()));
            if let Some((file, parent)) = archived {
                match parent {
                    Some(inner) => self.navigate_archive(file, inner),
                    None => {
                        let name = file
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned());
                        let folder = file
                            .parent()
                            .map(Path::to_path_buf)
                            .unwrap_or_else(root_dir);
                        let location = Location::Folder(folder);
                        self.push(location.clone());
                        self.show(location, name);
                    }
                }
                return;
            }
        }
        let Some(parent) = self.cwd.parent().map(Path::to_path_buf) else {
            return;
        };
        self.navigate(parent);
    }

    pub fn can_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_forward(&self) -> bool {
        self.at + 1 < self.history.len()
    }

    pub fn can_up(&self) -> bool {
        self.cwd.parent().is_some()
    }

    pub fn reload(&mut self) {
        // A read means the folders below may have changed too, so the index starts over.
        self.finder.invalidate();
        // A search shows matches from below while the folder's own rows are parked behind them.
        // The search runs again over the new index, and the read below still refreshes the
        // parked rows, so a rule's count and the list the cleared field shows are the folder as
        // it is now.
        if self.parked.is_some() {
            self.apply_filter();
        }
        let keep = self.selected.clone();
        let sort = self.sort.clone();
        let folders_first = self.config.folders_first;
        #[cfg(not(target_arch = "wasm32"))]
        if self.archive.is_some() {
            // An archive's central directory is a file on disk; reading it again is what makes
            // Refresh show an archive that changed under the window.
            self.scan.cancel();
            if let Some(scan) = self.read_archive(keep, sort, folders_first) {
                self.apply_scan(scan);
            }
            return;
        }
        let path = self.cwd.clone();
        // Every folder is read on the pool. A folder can sit on a drive that has gone to sleep,
        // or on a network share, and either takes seconds to answer: the frame that opens it
        // keeps painting and the rows land in a later poll, with the count saying "Reading…".
        self.scan.request(path, move |path| {
            Scan::read(path, keep, sort, folders_first)
        });
    }

    pub fn is_scanning(&self) -> bool {
        self.scan.is_pending()
    }

    pub(super) fn land_scan(&mut self) -> bool {
        let Some(scan) = self.scan.take() else {
            return false;
        };
        self.apply_scan(scan)
    }

    /// An index built on the worker has landed: the search runs again over it, so the rows the
    /// keystroke could not answer yet appear.
    pub(super) fn land_find(&mut self) -> bool {
        if self.finder.land().is_none() {
            return false;
        }
        if self.parked.is_some() {
            self.apply_filter();
        }
        true
    }

    /// Whether a search is showing and the folder is still being walked for it.
    pub fn is_indexing(&self) -> bool {
        self.parked.is_some() && self.finder.is_building()
    }

    fn apply_scan(&mut self, scan: Scan) -> bool {
        // A read still in flight for the folder around an archive must not land over the
        // archive's own listing, and the other way round.
        if scan.path != self.cwd || scan.archived != self.in_archive() {
            return false;
        }
        // A search parks the folder's rows while its matches are on screen. A read that lands
        // during one replaces that parked list, so clearing the field shows the folder as it is
        // now rather than as it was when the search began.
        if self.parked.is_some() {
            self.parked = Some(scan.entries);
        } else {
            self.entries = scan.entries;
        }
        self.error = scan.error;
        self.apply_rules();
        if scan.sort != self.sort || scan.folders_first != self.config.folders_first {
            self.sort_entries();
        }
        self.apply_filter();
        match self.pending_select.take() {
            Some((ids, reveal)) => self.select_after_read(ids, reveal),
            // A click while the read ran has chosen another row: focusing the captured one again
            // would take the selection and the preview back with it. `scan.keep` is the row that
            // was focused when the read was asked for, so the two differing is the change.
            None => match scan.keep {
                Some(id) if self.selected.as_deref() == Some(id.as_str()) => {
                    if self.is_visible(&id) {
                        self.focus_id(&id);
                    } else {
                        self.clear_selection();
                    }
                }
                _ => {}
            },
        }
        true
    }

    fn select_after_read(&mut self, ids: Vec<String>, reveal: bool) {
        let visible: BTreeSet<String> = self
            .visible
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .collect();
        self.selection = ids.into_iter().filter(|id| visible.contains(id)).collect();
        let Some(first) = self.selected_ids().first().cloned() else {
            self.clear_selection();
            return;
        };
        self.anchor = Some(first.clone());
        self.focus_id(&first);
        if reveal {
            self.pending_reveal = Some(first);
        }
    }

    #[cfg(test)]
    pub(crate) fn settle_scan(&mut self) {
        while self.scan.is_pending() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.land_scan();
        self.pending_reveal = None;
        // A folder switch also opens its watcher on a worker; the tests that count the handles
        // the app holds wait for that too. `settle` leaves the open for the next poll, which
        // owes the read the same way a frame does.
        self.watch.settle();
    }

    // A search-index walk runs on the pool too, so a test waits for it the same way.
    #[cfg(test)]
    pub(crate) fn settle_find(&mut self) {
        while self.finder.is_building() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.land_find();
    }

    // The read sorted as asked; a sort change since then reorders the rows here. A search's
    // matches keep the order the search ranked them in, so the folder's parked rows are the ones
    // a header sort reorders: clearing the field then finds the order the header shows.
    pub fn sort_entries(&mut self) {
        let (column, direction) = self.sort.clone();
        let folders_first = self.config.folders_first;
        match self.parked.as_mut() {
            Some(parked) => sort_rows(parked, &column, direction, folders_first),
            None => sort_rows(&mut self.entries, &column, direction, folders_first),
        }
    }

    /// Opens the pane in the chosen folder, or in the folder on screen when the chosen row is a
    /// file. The pane keeps the shell it already has.
    pub fn open_terminal_in_selection(&mut self) {
        let path = self
            .selected_entry()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
            .unwrap_or_else(|| self.cwd.clone());
        self.term.open(path);
    }

    pub fn entry_hidden(&self, entry: &Entry) -> bool {
        // A folder with no entry rules hides nothing by rule, and turning every row's path into a
        // string to look for one costs more than the rest of the filter does.
        if self.rules.has_entries() {
            let path = entry.path.to_string_lossy();
            if let Some(hidden) = self.rules.hidden(&crate::rules::EntryRef {
                path: &path,
                name: &entry.name,
                is_dir: entry.is_dir,
            }) {
                return hidden;
            }
        }
        !self.show_hidden && entry.hidden()
    }

    /// Shows the matches from the folder on screen and the folders below it, and puts the
    /// folder's own rows back when the field is empty.
    fn apply_scope(&mut self, query: &str) {
        if query.is_empty() {
            if let Some(parked) = self.parked.take() {
                self.entries = parked;
            }
            self.search_truncated = false;
            return;
        }
        // An archive's rows are already in memory, so its search only filters the folder on
        // screen: there is no package index to walk.
        #[cfg(not(target_arch = "wasm32"))]
        if self.archive.is_some() {
            self.search_truncated = false;
            return;
        }
        let found = self.finder.find(&self.cwd, query, SEARCH_LIMIT);
        if self.parked.is_none() {
            self.parked = Some(std::mem::take(&mut self.entries));
        }
        self.search_truncated = found.truncated;
        self.entries = found.entries;
    }

    pub fn apply_filter(&mut self) {
        self.stop_scrolling();
        let query = self.search.text.trim().to_lowercase();
        self.apply_scope(&query);
        // The search has already chosen the matches, so only the folder's own rows need the
        // name check; the path bar keeps counting the folder, not what was found below it.
        let searching = self.parked.is_some();
        let mut visible = Vec::with_capacity(self.entries.len());
        let mut unhidden = 0;
        for (index, entry) in self.entries.iter().enumerate() {
            if self.entry_hidden(entry) {
                continue;
            }
            unhidden += 1;
            if query.is_empty() || searching || contains_folded(&entry.name, &query) {
                visible.push(index);
            }
        }
        self.visible = visible;
        // A search below the folder shows its matches, not the folder's rows, so the count comes
        // from the listing that was parked rather than from what is on screen.
        self.unhidden = if searching {
            self.parked
                .iter()
                .flatten()
                .filter(|entry| !self.entry_hidden(entry))
                .count()
        } else {
            unhidden
        };
        self.keys_version = self.keys_version.wrapping_add(1);
        self.prune_to_visible();
    }

    /// Drops the rows a filter no longer shows from the selection, the anchor and the preview.
    /// `visible` keeps the entries' own order, so one id is found in it by a scan; only a
    /// selection too large for that pays for a set of every visible id, which is what a folder of
    /// 20,000 rows would otherwise build on every keystroke.
    fn prune_to_visible(&mut self) {
        if self.selection.is_empty() && self.anchor.is_none() && self.selected.is_none() {
            return;
        }
        let kept: Option<HashSet<&str>> = (self.selection.len() > 8).then(|| {
            self.visible
                .iter()
                .map(|&i| self.entries[i].id.as_str())
                .collect()
        });
        let entries = &self.entries;
        let visible = &self.visible;
        let shown = |id: &str| match &kept {
            Some(set) => set.contains(id),
            None => visible.iter().any(|&i| entries[i].id == id),
        };
        self.selection.retain(|id| shown(id));
        if self.anchor.as_deref().is_some_and(|id| !shown(id)) {
            self.anchor = None;
        }
        // A filter that hides the focused row ends the work that row started. Its walk, read and
        // picture job still hold a row nobody can see otherwise, so the focus is dropped through
        // `clear_focus`, which is where that work is called off. The selection and the anchor are
        // left to the `retain` and the anchor check above: the rows still shown keep theirs.
        let focus_hidden = self.selected.as_deref().is_some_and(|id| !shown(id));
        if focus_hidden {
            self.clear_focus();
        }
    }

    pub(super) fn is_visible(&self, id: &str) -> bool {
        self.visible.iter().any(|&i| self.entries[i].id == id)
    }

    pub fn toggle_hidden(&mut self) {
        let on = !self.show_hidden;
        self.show_hidden = on;
        if self.rule_presentation().show_hidden.is_some() {
            self.visit.show_hidden = Some(on);
        } else {
            self.config.show_hidden = on;
            self.remember(Setting::ShowHidden, on);
        }
        self.apply_filter();
    }

    /// Flips one setting and applies what depends on it. The exhaustive match is where a
    /// setting's side effects live; a new setting must be given one here.
    pub fn toggle_setting(&mut self, setting: Setting) {
        let on = !setting.value(&self.config);
        self.config.remember(setting, on);
        match setting {
            Setting::ShowHidden => {
                self.apply_rules();
                self.apply_filter();
            }
            Setting::Inspector => self.inspector.set_open(on),
            Setting::GridLayout => {
                let before = self.layout;
                self.layout_cut = false;
                self.apply_rules();
                if self.layout != before {
                    self.stop_scrolling();
                }
            }
            Setting::FoldersFirst => {
                self.sort_entries();
                self.apply_filter();
            }
            Setting::ScrollInertia => {
                if !on {
                    self.stop_coasting();
                }
            }
            Setting::Overscroll => {
                if !on {
                    self.stop_bouncing();
                }
            }
            Setting::ConfirmTrash
            | Setting::ConfirmDelete
            | Setting::ShowKind
            | Setting::ShowSize
            | Setting::ShowModified
            | Setting::ShowThumbnails
            | Setting::SystemIcons
            | Setting::ZebraStripes => {}
        }
        self.save_setting(setting);
    }

    pub fn toggle_layout(&mut self) {
        self.layout = if self.is_grid() {
            Layout::List
        } else {
            Layout::Grid
        };
        self.layout_cut = false;
        self.stop_scrolling();
        if self.rule_presentation().layout.is_some() {
            self.visit.layout = Some(self.layout);
        } else {
            self.remember_presentation();
        }
    }

    pub fn open_header_menu(&mut self, at: rune::PointerPress) {
        self.header_menu = Some(at);
    }

    pub fn close_header_menu(&mut self) {
        self.header_menu = None;
    }

    fn remember(&mut self, changed: Setting, on: bool) {
        self.config.remember(changed, on);
        self.save_setting(changed);
    }

    pub fn reset_setting(&mut self, setting: Setting) {
        self.config.reset(setting);
        let _ = self.store.edit(crate::config::CONFIG, |doc| {
            crate::settings::Settings::clear(doc, setting)
        });
        self.apply_rules();
        self.sort_entries();
        self.apply_filter();
        self.inspector.set_open(self.config.inspector);
        if !self.config.scroll_inertia {
            self.stop_coasting();
        }
        if !self.config.overscroll {
            self.stop_bouncing();
        }
    }

    pub fn sort_column(&self) -> (&str, SortDir) {
        (self.sort.0.as_str(), self.sort.1)
    }

    pub fn sort_by(&mut self, column: &str) {
        self.sort = if self.sort.0 == column {
            (column.to_owned(), self.sort.1.flip())
        } else {
            (column.to_owned(), SortDir::Ascending)
        };
        let rule = self.rule_presentation();
        if rule.sort.is_some() || rule.direction.is_some() {
            self.visit.sort = Some(SortKey::from_column(column).unwrap_or(SortKey::Name));
            self.visit.direction = Some(self.sort.1);
        } else {
            self.remember_presentation();
        }
        self.sort_entries();
        self.apply_filter();
    }

    pub fn resize_column(&mut self, column: &str, width: f32) {
        match column {
            "kind" => self.kind_width = width.clamp(80.0, 320.0),
            "size" => self.size_width = width.clamp(64.0, 320.0),
            "modified" => self.date_width = width.clamp(100.0, 420.0),
            _ => {}
        }
    }

    pub fn reset_column(&mut self, column: &str) {
        match column {
            "kind" => self.kind_width = 150.0,
            "size" => self.size_width = 92.0,
            "modified" => self.date_width = 158.0,
            _ => {}
        }
        self.remember_columns();
    }

    pub fn remember_columns(&mut self) {
        let columns = [self.kind_width, self.size_width, self.date_width];
        self.save_session(|session| session.remember_columns(columns));
    }

    pub fn phrase_for_count(&self) -> String {
        if self.is_scanning() {
            return "Reading…".into();
        }
        if self.is_indexing() {
            return "Searching…".into();
        }
        let shown = self.visible.len();
        // The walk stopped before the folders ran out, so the count is a floor, not a total.
        if self.search_truncated {
            return format!("{shown}+ matches");
        }
        let chosen = self.selection_len();
        if chosen > 1 {
            let size = self.selection_size();
            let suffix = if size > 0 {
                format!(" · {}", crate::format::size(size))
            } else {
                String::new()
            };
            return format!("{chosen} of {shown} selected{suffix}");
        }
        let total = self.unhidden;
        let noun = if shown == 1 { "item" } else { "items" };
        if self.search.text.trim().is_empty() {
            format!("{shown} {noun}")
        } else {
            format!("{shown} of {total} {noun}")
        }
    }
}
