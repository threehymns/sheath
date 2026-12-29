use crate::app::{App, Location};
use crate::rules::SortKey;
use crate::settings::Setting;
use rune_kit::SortDir;
use std::path::{Path, PathBuf};

use super::scan::{SEARCH_LIMIT, Scan};

use super::*;

impl App {
    /// Opens a folder, leaving an archive if one was showing.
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
        self.in_archive() || self.cwd.parent().is_some()
    }

    /// An explicit Refresh: on the web build a granted folder's listing is cached, so the
    /// cache is dropped first or the reload below would read the same rows back. Internal
    /// reloads (a landing, a write) must not invalidate — the landing itself would loop.
    pub fn refresh(&mut self) {
        crate::vfs::invalidate(&self.cwd);
        // An explicit Refresh re-reads an archive even when its entries were just read
        // for the showing on screen.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(archive) = &mut self.archive {
            archive.mark_stale();
        }
        self.reload();
    }

    pub fn reload(&mut self) {
        // A read means the folders below may have changed too, so the index starts over.
        self.finder.invalidate(&self.cwd);
        // While a search shows, this read refreshes the folder's parked rows; the query runs
        // again once the rebuilt index lands.
        let keep = self.listing.focused().map(str::to_owned);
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

    /// Clears the error a successful action leaves behind, including a deferred one for
    /// this folder: a refusal deferred against an outstanding refresh must not resurrect
    /// on some later refresh after the user has moved on and succeeded at something else.
    pub(super) fn clear_error(&mut self) {
        self.error = None;
        if self
            .deferred_error
            .as_ref()
            .is_some_and(|(folder, _)| folder == &self.cwd)
        {
            self.deferred_error = None;
        }
    }

    pub(crate) fn land_scan(&mut self, tx: &mut Tx) -> bool {
        let Some(scan) = self.scan.take() else {
            return false;
        };
        let landed = self.apply_scan(scan);
        // Say the folder is ready once, at the landing itself: the rows changing on
        // screen is the only sign a screen reader otherwise gets, and the walk lands
        // exactly once because `take` spends the scan. A scan that landed with an
        // error says the error instead of claiming readiness.
        // Only for a folder not just announced: watcher reloads land scans
        // constantly, and repeating the same folder's readiness per landing
        // would talk over every other announcement.
        if landed
            && self.error.is_none()
            && self.announced_folder.as_deref() != Some(self.cwd.as_path())
        {
            self.announced_folder = Some(self.cwd.clone());
            tx.announce(
                format!("Folder contents ready: {}", self.cwd.display()),
                rune::LiveRegion::Polite,
            );
        }
        landed
    }

    /// An index built on the worker has landed: the search runs again over it, so the rows the
    /// keystroke could not answer yet appear.
    pub(super) fn land_find(&mut self) -> bool {
        if self.finder.land().is_none() {
            return false;
        }
        if self.listing.is_searching() {
            self.apply_filter();
        }
        // A selection owed from a read that landed while the search was still walking (a
        // renamed search hit, say) answers here, where its rows now are — but only while
        // that search is still the one on screen: after it ends, its ids are spent rather
        // than overriding the folder-row selection made in their place.
        if let Some((ids, reveal)) = self.pending_select.take() {
            let ids: Vec<String> = if self.listing.is_searching() {
                ids
            } else {
                ids.into_iter()
                    .filter(|id| !super::entry::is_search_id(id))
                    .collect()
            };
            if !ids.is_empty() {
                self.select_after_read(ids, reveal);
            }
        }
        true
    }

    /// Whether a search is showing and the folder is still being walked for it.
    pub fn is_indexing(&self) -> bool {
        self.listing.is_searching() && self.finder.is_building()
    }

    fn apply_scan(&mut self, scan: Scan) -> bool {
        // A read still in flight for the folder around an archive must not land over the
        // archive's own listing, and the other way round.
        if scan.path != self.cwd || scan.archived != self.in_archive() {
            // That scan was for a folder the window has left. An error owed by the folder on
            // screen is not this scan's to apply or discard.
            return false;
        }
        // A search parks the folder's rows while its matches are on screen. A read that lands
        // during one replaces that parked list, so clearing the field shows the folder as it is
        // now rather than as it was when the search began.
        let placeholder = scan.placeholder;
        let failed = scan.error.is_some();
        let partial = scan.partial;
        self.listing.adopt(scan.entries);
        self.error = scan.error;
        if self
            .deferred_error
            .as_ref()
            .is_some_and(|(folder, _)| folder == &self.cwd)
            && let Some((_, error)) = self.deferred_error.take()
        {
            self.error = Some(error);
        }
        self.visit_snapshot = !placeholder && !failed && !partial;
        if self.visit_snapshot {
            self.visit_count = Some(self.listing.folder_len());
            self.prune_visit();
        }
        self.apply_rules();
        if !scan.sorted || scan.sort != self.sort || scan.folders_first != self.config.folders_first
        {
            self.sort_entries();
        }
        self.apply_filter();
        match self.pending_select.take() {
            // While a search is still walking — or the landing listing is still empty
            // (a web folder whose fetch has not landed reads empty first) — a selection
            // owed matches nothing yet: it waits for the real rows instead of being
            // spent on the wrong list (navigation clears it via show()).
            Some((ids, reveal))
                if (self.listing.is_searching() || self.listing.is_empty())
                    && !ids.iter().any(|id| self.listing.find(id).is_some()) =>
            {
                self.pending_select = Some((ids, reveal));
            }
            Some((ids, reveal)) => self.select_after_read(ids, reveal),
            // A refresh answers for the row focused when the new rows land, which a click during
            // the read can have changed. `focus_id` keeps the finished preview on screen while
            // the read for it runs again, so reloading the same row does not flash a placeholder
            // and a row whose contents changed is read again.
            None if scan.keep.is_some() => match self.listing.focused().map(str::to_owned) {
                Some(id) if self.is_visible(&id) => self.focus_id(&id),
                _ => {}
            },
            None => {}
        }
        true
    }

    fn select_after_read(&mut self, ids: Vec<String>, reveal: bool) {
        self.listing.replace_selection(ids.into_iter().collect());
        let Some(first) = self.listing.focused().map(str::to_owned) else {
            self.clear_selection();
            return;
        };
        self.previewed = None;
        self.sync_focus();
        if reveal {
            self.pending_reveal = Some(first);
        }
    }

    #[cfg(test)]
    pub(crate) fn settle_scan(&mut self) {
        while self.scan.is_pending() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.land_scan(&mut Tx::default());
        // A folder switch also opens its watcher on a worker; the tests that count the handles
        // the app holds wait for that too. `settle` leaves the open for the next poll, which
        // owes the read the same way a frame does.
        self.watch.settle();
    }

    // A search-index walk runs on the pool too, so a test waits for it the same way.
    #[cfg(test)]
    pub(crate) fn settle_find(&mut self) {
        while self.finder.is_building() || self.land_find() {
            while self.finder.is_building() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    // The read sorted as asked; a sort change since then reorders the rows here. A search's
    // matches keep the order the search ranked them in, so the folder's parked rows are the ones
    // a header sort reorders: clearing the field then finds the order the header shows. A big
    // name/kind sort runs on the worker (`sort::Sorter`) and lands in a later poll; the scalar
    // size/modified columns and small listings sort here, superseding any worker sort in flight.
    pub fn sort_entries(&mut self) {
        let collates = !matches!(self.sort.0.as_str(), "size" | "modified");
        if collates && self.listing.sort_len() > super::sort::WORKER_THRESHOLD {
            self.sorter.request(
                &self.listing,
                &self.cwd,
                self.in_archive(),
                self.sort.clone(),
                self.config.folders_first,
            );
            return;
        }
        self.sorter.cancel();
        self.listing.sort(&self.sort, self.config.folders_first);
    }

    /// Opens the pane in the chosen folder, or in the folder holding the chosen row when it is
    /// a file — a search hit below the folder on screen opens in its own folder, not the search
    /// root. The pane keeps the shell it already has.
    pub fn open_terminal_in_selection(&mut self) {
        let path = terminal_dir(self.selected_entry(), &self.cwd, self.in_archive());
        self.open_terminal_at(path);
    }

    /// Opens the terminal in the folder on screen, whatever is selected: the empty-space
    /// menu's "here" is this folder, not the selection.
    pub fn open_terminal_here(&mut self) {
        let path = self.cwd.clone();
        self.open_terminal_at(path);
    }

    /// Drops the search-carrying ids from the selection a read still owes, keeping plain
    /// folder-row ids: they answer to the folder itself, which a query change leaves be.
    fn drop_search_pending(&mut self) {
        if let Some((mut ids, reveal)) = self.pending_select.take() {
            ids.retain(|id| !super::entry::is_search_id(id));
            if !ids.is_empty() {
                self.pending_select = Some((ids, reveal));
            }
        }
    }

    /// A visit override only stands while the rule it overrode still applies: once the rule
    /// stops matching, a stale override would outvote the next toggle on the following scan.
    /// A web listing still being fetched reads empty first, and a failed read leaves empty
    /// rows too, so neither is a completed zero-item folder and neither may prune the override.
    fn prune_visit(&mut self) {
        if self.pick.is_some() || !self.visit_snapshot || crate::vfs::listing_pending(&self.cwd) {
            return;
        }
        let rule = self.rule_presentation();
        if rule.layout.is_none() {
            self.visit.layout = None;
        }
        if rule.show_hidden.is_none() {
            self.visit.show_hidden = None;
        }
        if rule.sort.is_none() && rule.direction.is_none() {
            self.visit.sort = None;
            self.visit.direction = None;
        }
    }

    pub fn apply_filter(&mut self) {
        let query = self.search.text.trim().to_lowercase();
        self.watch
            .retarget_with(&self.cwd, !query.is_empty() && !self.in_archive());
        // A query cleared or replaced retires the selection the old search parked: while
        // the same search runs on, that selection stays owed and answers when its rows do.
        let replaced = !self.search_applied.is_empty() && self.search_applied != query;
        self.search_applied.clone_from(&query);
        if replaced {
            self.drop_search_pending();
        }
        // A folder below takes the recursive walk; an archive's entries are already in
        // memory, so its search filters them all — as deep as the folder search reaches.
        let found = if query.is_empty() {
            None
        } else if self.in_archive() {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.archive
                    .as_ref()
                    .map(|archive| archive.search(&query, SEARCH_LIMIT, self.show_hidden))
            }
            #[cfg(target_arch = "wasm32")]
            {
                None
            }
        } else {
            Some(
                self.finder
                    .find(&self.cwd, &query, SEARCH_LIMIT, self.show_hidden),
            )
        };
        self.listing
            .apply(&query, found, &self.rules, self.show_hidden);
        if replaced
            && query.is_empty()
            && let Some((ids, reveal)) = self.pending_select.take()
        {
            if ids.iter().any(|id| self.listing.find(id).is_some()) {
                self.select_after_read(ids, reveal);
                return;
            }
            self.pending_select = Some((ids, reveal));
        }
        self.sync_focus();
    }

    pub(super) fn is_visible(&self, id: &str) -> bool {
        self.listing.is_shown(id)
    }

    pub fn toggle_hidden(&mut self) {
        let on = !self.show_hidden;
        self.show_hidden = on;
        self.prune_visit();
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
                self.prune_visit();
                self.apply_rules();
                self.apply_filter();
            }
            Setting::Inspector => self.inspector.set_open(on),
            Setting::GridLayout => {
                let before = self.layout;
                self.layout_cut = false;
                self.prune_visit();
                self.apply_rules();
                if self.layout != before {
                    self.reveal_focused();
                }
            }
            Setting::FoldersFirst => {
                self.sort_entries();
                self.apply_filter();
                self.reveal_focused();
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

    /// Chooses the window's backdrop material and applies it to the open window.
    pub fn set_material(&mut self, material: crate::material::Material) {
        // A picker changes nothing on disk, the config file included, as in `save_setting`.
        if self.pick.is_some() {
            self.config.set_material(material);
            crate::material::apply(material);
            return;
        }
        // Only a saved choice changes the window and the panel; a failed write leaves both
        // on the saved value.
        if self
            .store
            .edit(crate::config::CONFIG, |doc| {
                crate::settings::Settings::write_material(doc, material)
            })
            .is_ok()
        {
            self.config.set_material(material);
            crate::material::apply(material);
            self.raise_config_notices();
        }
    }

    /// Back to no material, taking the key out of `config.kdl`.
    pub fn reset_material(&mut self) {
        // A picker changes nothing on disk, the config file included, as in `save_setting`.
        if self.pick.is_some() {
            self.config.reset_material();
            crate::material::apply(self.config.material);
            return;
        }
        // A failed write keeps the saved material, so Reset stays and can retry.
        if self
            .store
            .edit(
                crate::config::CONFIG,
                crate::settings::Settings::clear_material,
            )
            .is_ok()
        {
            self.config.reset_material();
            crate::material::apply(self.config.material);
            self.raise_config_notices();
        }
    }

    pub fn toggle_layout(&mut self) {
        self.layout = if self.is_grid() {
            Layout::List
        } else {
            Layout::Grid
        };
        self.layout_cut = false;
        self.reveal_focused();
        self.prune_visit();
        if self.rule_presentation().layout.is_some() {
            self.visit.layout = Some(self.layout);
        } else {
            self.remember_layout();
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
        // A picker changes nothing in the config file, a reset included: the setting goes back
        // to its default for the dialog alone, as a toggle there moves without being written.
        if self.pick.is_none() {
            let _ = self.store.edit(crate::config::CONFIG, |doc| {
                crate::settings::Settings::clear(doc, setting)
            });
        }
        let before = self.layout;
        self.prune_visit();
        self.apply_rules();
        match setting {
            // Only the settings whose reset changes what the listing shows get the
            // re-sort/re-filter a toggle would do; resetting an unrelated setting must
            // not re-read the folder under the user's feet.
            Setting::ShowHidden => self.apply_filter(),
            Setting::FoldersFirst => {
                self.sort_entries();
                self.apply_filter();
                self.reveal_focused();
            }
            Setting::GridLayout => {
                self.apply_filter();
                if self.layout != before {
                    // A layout reset strands the focused tile exactly like a layout
                    // toggle does; reveal it under the new layout.
                    self.layout_cut = false;
                    self.reveal_focused();
                }
            }
            _ => {}
        }
        self.inspector.set_open(self.config.inspector);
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
        self.prune_visit();
        let rule = self.rule_presentation();
        if rule.sort.is_some() || rule.direction.is_some() {
            self.visit.sort = Some(SortKey::from_column(column).unwrap_or(SortKey::Name));
            self.visit.direction = Some(self.sort.1);
        } else {
            self.remember_sort();
        }
        self.sort_entries();
        self.apply_filter();
        self.reveal_focused();
    }

    pub fn resize_column(&mut self, column: &str, width: f32) {
        // Snap to a 4pt grid: a drag's sub-pixel wobble then stores the same
        // width the header and every row already read, so RowVersion's
        // `to_bits` widths keep memoizing instead of rebuilding each row.
        // Every clamp bound is a multiple of 4, so the snapped value stays
        // inside the clamp.
        fn snapped(width: f32, min: f32, max: f32) -> f32 {
            (width.clamp(min, max) / 4.0).round() * 4.0
        }
        match column {
            "kind" => self.kind_width = snapped(width, 80.0, 320.0),
            "size" => self.size_width = snapped(width, 64.0, 320.0),
            "modified" => self.date_width = snapped(width, 100.0, 420.0),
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
        let shown = self.listing.len();
        // The walk stopped before the folders ran out, so the count is a floor, not a total.
        if self.listing.truncated() {
            return format!("{shown}+ matches");
        }
        let chosen = self.selection_len();
        if chosen > 1 {
            let (folders, size) = self.selection_stats();
            let suffix = if size > 0 && folders == 0 {
                format!(" · {}", crate::format::size(size))
            } else {
                String::new()
            };
            return format!("{chosen} of {shown} selected{suffix}");
        }
        let total = self.listing.total();
        if self.search.text.trim().is_empty() {
            let noun = if shown == 1 { "item" } else { "items" };
            format!("{shown} {noun}")
        } else {
            let noun = if total == 1 { "item" } else { "items" };
            format!("{shown} of {total} {noun}")
        }
    }
}

/// Where "Open Terminal Here" on a row lands: the row for a folder, its holding folder for a
/// file, `cwd` when nothing is chosen. Archived rows run through the archive file, so they
/// keep `cwd` (the folder holding the archive), as the menu/command already refuse archives.
fn terminal_dir(entry: Option<&Entry>, cwd: &Path, archived: bool) -> PathBuf {
    if archived {
        return cwd.to_path_buf();
    }
    match entry {
        Some(entry) if entry.is_dir => entry.path.clone(),
        Some(entry) => entry
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| cwd.to_path_buf()),
        None => cwd.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::terminal_dir;
    use crate::app::{App, Entry};
    use crate::keybinds::Keybinds;
    use crate::settings::Settings;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn entry(path: &str, is_dir: bool) -> Entry {
        let mut entry = Entry::fixture(path.rsplit('/').next().unwrap(), is_dir);
        entry.path = PathBuf::from(path);
        entry
    }

    fn fixture() -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("alpha")).unwrap();
        fs::create_dir(dir.path().join(".secret")).unwrap();
        fs::write(dir.path().join("file2.txt"), "two").unwrap();
        fs::write(dir.path().join("file10.txt"), "ten!").unwrap();
        fs::write(dir.path().join("notes.md"), "# Notes\n\nHello preview.\n").unwrap();
        dir
    }

    fn open_app(dir: &TempDir) -> App {
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.store = crate::config::Store::none();
        app.keybinds = Keybinds::defaults();
        app.recorders = Keybinds::recorders();
        app.inspector.set_open(app.config.inspector);
        app.views = crate::views::Views::default();
        app.rules = crate::rules::Rules::default();
        app.rule_error = None;
        app.reload();
        app.settle_scan();
        app
    }

    fn open_app_in_config_dir(dir: &TempDir) -> App {
        let mut app = open_app(dir);
        app.store = crate::config::Store::at(dir.path().to_path_buf());
        app.keybinds = actions_kdl::keybinds::read(app.store.doc(crate::config::KEYBINDS));
        app.recorders = Keybinds::recorders();
        app.config = Settings::from_doc(app.store.doc(crate::config::CONFIG));
        app.inspector.set_open(app.config.inspector);
        app.views = crate::views::Views::at(dir.path().join("views.kdl"));
        app.reload_rules();
        app.reload();
        app.settle_scan();
        app
    }

    #[test]
    fn a_file_row_opens_the_terminal_in_its_holding_folder() {
        let cwd = Path::new("/work");
        let hit = entry("/work/alpha/deep/notes.md", false);
        let folder = entry("/work/alpha/deep", true);
        // (row, archived, want): archived rows stay in `cwd`, like an unchosen row.
        let cases = [
            (Some(&hit), false, Path::new("/work/alpha/deep")),
            (Some(&folder), false, Path::new("/work/alpha/deep")),
            (Some(&hit), true, cwd),
            (Some(&folder), true, cwd),
            (None, false, cwd),
        ];
        for (row, archived, want) in cases {
            assert_eq!(terminal_dir(row, cwd, archived), want);
        }
    }

    #[test]
    fn a_visit_override_does_not_outvote_a_toggle_after_its_rule_stops_applying() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(
            dir.path().join("config.kdl"),
            format!(
                "folder-rule \"here\" {{\n    match path={} min-items=4\n    layout grid\n}}\n",
                crate::rules::quote(&dir.path().display().to_string())
            ),
        )
        .unwrap();
        let mut app = open_app_in_config_dir(&dir);
        assert!(app.is_grid(), "the rule opens the folder in the grid");
        app.toggle_layout();
        assert!(!app.is_grid(), "the toolbar overrides for the visit");
        for name in ["c.txt", "d.txt"] {
            fs::remove_file(dir.path().join(name)).unwrap();
        }
        app.reload();
        app.settle_scan();
        assert!(
            app.rule_presentation().layout.is_none(),
            "the rule no longer matches after the files are removed"
        );
        assert!(
            app.visit.layout.is_none(),
            "the stale visit override was pruned with the rule"
        );
        app.toggle_layout();
        assert!(app.is_grid(), "the toggle after the rule stopped applies");
        app.reload();
        app.settle_scan();
        assert!(app.is_grid(), "and the next scan keeps the toggle");
    }

    fn scan_for(
        app: &App,
        entries: Vec<Entry>,
        error: Option<String>,
        placeholder: bool,
        partial: bool,
    ) -> crate::app::scan::Scan {
        crate::app::scan::Scan {
            path: app.cwd.clone(),
            entries,
            error,
            archived: false,
            keep: None,
            sort: app.sort.clone(),
            folders_first: app.config.folders_first,
            sorted: true,
            placeholder,
            partial,
        }
    }

    #[test]
    fn a_placeholder_scan_does_not_prune_the_visit_override() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(
            dir.path().join("config.kdl"),
            format!(
                "folder-rule \"here\" {{\n    match path={} min-items=4\n    layout grid\n}}\n",
                crate::rules::quote(&dir.path().display().to_string())
            ),
        )
        .unwrap();
        let mut app = open_app_in_config_dir(&dir);
        assert!(app.is_grid());
        app.toggle_layout();
        assert!(!app.is_grid());
        assert!(app.visit.layout.is_some());

        let placeholder = scan_for(&app, Vec::new(), None, true, false);
        assert!(app.apply_scan(placeholder));
        assert!(
            app.visit.layout.is_some(),
            "the placeholder scan does not prune the override"
        );
        assert!(!app.is_grid(), "the visit override still wins");

        app.reload();
        app.settle_scan();
        assert!(
            app.visit.layout.is_some(),
            "the completed listing keeps the override"
        );
        assert!(!app.is_grid());
    }

    #[test]
    fn a_failed_scan_does_not_prune_the_visit_override() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(
            dir.path().join("config.kdl"),
            format!(
                "folder-rule \"here\" {{\n    match path={} min-items=4\n    layout grid\n}}\n",
                crate::rules::quote(&dir.path().display().to_string())
            ),
        )
        .unwrap();
        let mut app = open_app_in_config_dir(&dir);
        assert!(app.is_grid());
        app.toggle_layout();
        assert!(!app.is_grid());
        assert!(app.visit.layout.is_some());

        let failed = scan_for(
            &app,
            Vec::new(),
            Some("Couldn’t open the folder".to_owned()),
            false,
            false,
        );
        assert!(app.apply_scan(failed));
        assert!(
            app.visit.layout.is_some(),
            "the failed read does not prune the override"
        );
        assert!(!app.is_grid(), "the visit override still wins");

        app.toggle_hidden();
        assert!(
            app.visit.layout.is_some(),
            "a setting action does not prune against the failed snapshot"
        );
        app.toggle_layout();
        assert!(
            app.is_grid(),
            "the toggle applies against the last valid count"
        );
        assert!(app.visit.layout.is_some());
    }

    #[test]
    fn a_partial_scan_does_not_prune_the_visit_override() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(
            dir.path().join("config.kdl"),
            format!(
                "folder-rule \"here\" {{\n    match path={} min-items=4\n    layout grid\n}}\n",
                crate::rules::quote(&dir.path().display().to_string())
            ),
        )
        .unwrap();
        let mut app = open_app_in_config_dir(&dir);
        assert!(app.is_grid());
        app.toggle_layout();
        assert!(!app.is_grid());
        assert!(app.visit.layout.is_some());

        let partial = scan_for(&app, Vec::new(), None, false, true);
        assert!(app.apply_scan(partial));
        assert!(
            app.visit.layout.is_some(),
            "the partial read does not prune the override"
        );
        assert!(!app.is_grid(), "the visit override still wins");

        app.toggle_hidden();
        assert!(
            app.visit.layout.is_some(),
            "a setting action does not prune against the partial snapshot"
        );
        app.toggle_layout();
        assert!(
            app.is_grid(),
            "the toggle applies against the last valid count"
        );
        assert!(app.visit.layout.is_some());
    }

    #[test]
    fn the_count_phrase_pluralizes_by_the_total_when_searching() {
        let dir = fixture();
        let mut app = open_app(&dir);
        app.search = rune::TextEdit::new("notes");
        app.apply_filter();
        app.settle_find();
        assert_eq!(app.phrase_for_count(), "1 of 4 items");

        let one = tempfile::tempdir().unwrap();
        fs::write(one.path().join("only.txt"), "x").unwrap();
        let mut app = open_app(&one);
        app.search = rune::TextEdit::new("missing");
        app.apply_filter();
        app.settle_find();
        assert_eq!(app.phrase_for_count(), "0 of 1 item");
    }

    #[test]
    fn a_plain_pending_selection_is_spent_when_the_search_clears() {
        let dir = fixture();
        let mut app = open_app(&dir);
        app.search = rune::TextEdit::new("file");
        app.apply_filter();
        app.settle_find();
        app.pending_select = Some((vec![super::super::entry::row_id(None, "notes.md")], true));
        app.reload();
        app.settle_scan();
        assert!(
            app.pending_select.is_some(),
            "the plain selection waits while the search shows"
        );
        app.search = rune::TextEdit::new("");
        app.apply_filter();
        assert_eq!(
            app.selected(),
            Some("f:notes.md"),
            "clearing the search spends the selection it kept"
        );
        assert!(app.pending_select.is_none());
    }

    fn app_with_pending_selection() -> (TempDir, App) {
        let dir = fixture();
        let mut app = open_app(&dir);
        app.search = rune::TextEdit::new("file");
        app.apply_filter();
        app.settle_find();
        app.pending_select = Some((vec![super::super::entry::row_id(None, "notes.md")], true));
        app.reload();
        app.settle_scan();
        assert!(
            app.pending_select.is_some(),
            "the plain selection waits while the search shows"
        );
        (dir, app)
    }

    #[test]
    fn an_explicit_selection_retires_a_pending_selection() {
        let (_dir, mut app) = app_with_pending_selection();
        let index = (0..app.listing.len())
            .find(|&i| app.listing.row_id(i) == Some("f:file2.txt"))
            .expect("the search result is listed");
        app.click_row(index, rune::Mods::default(), &mut rune::Tx::default());
        assert!(
            app.pending_select.is_none(),
            "clicking a row retires the pending selection"
        );
        app.search = rune::TextEdit::new("");
        app.apply_filter();
        assert_eq!(
            app.selected(),
            Some("f:file2.txt"),
            "clearing the search keeps the row the user chose"
        );
    }

    #[test]
    fn explicit_selection_actions_retire_a_pending_selection() {
        for action in [
            "deselect all",
            "typeahead",
            "select all",
            "invert",
            "row menu",
        ] {
            let (_dir, mut app) = app_with_pending_selection();
            match action {
                "deselect all" => app.deselect_all(),
                "typeahead" => {
                    assert!(
                        app.typeahead_select("f", &mut rune::Tx::default()),
                        "typeahead finds a shown row"
                    );
                }
                "select all" => app.select_all(),
                "invert" => app.invert_selection(),
                "row menu" => {
                    let index = (0..app.listing.len())
                        .find(|&i| app.listing.row_id(i) == Some("f:file2.txt"))
                        .expect("the search result is listed");
                    app.open_row_menu(index, rune::PointerPress { x: 0.0, y: 0.0 });
                }
                _ => unreachable!(),
            }
            assert!(
                app.pending_select.is_none(),
                "{action} retires the pending selection"
            );
            app.search = rune::TextEdit::new("");
            app.apply_filter();
            assert!(
                !app.is_selected("f:notes.md"),
                "{action}: clearing the search does not apply the old pending selection"
            );
        }
    }
}
