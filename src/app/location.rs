//! Where the window is looking: a folder on disk, or a folder inside an archive.
//!
//! The list, the history and the path bar all speak this one type. An archive is a file, so
//! opening its row switches the list from the folder around it to the archive's own entries, and
//! leaving it switches back. Keeping both cases here is what lets Back, Forward, Up and a crumb
//! cross that boundary without knowing which side they are on.

use super::App;
#[cfg(not(target_arch = "wasm32"))]
use super::scan::Scan;
#[cfg(not(target_arch = "wasm32"))]
use rune_kit::SortDir;
use std::path::{Component, PathBuf};

/// Where the window is looking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Folder(PathBuf),
    // Only the desktop build opens archives, so the web build never builds this variant.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Archive {
        file: PathBuf,
        inner: String,
    },
}

impl Location {
    /// The path a person reads, with the archive file standing in for a folder.
    pub fn label(&self) -> String {
        match self {
            Location::Folder(path) => path.display().to_string(),
            Location::Archive { file, inner } if inner.is_empty() => file.display().to_string(),
            Location::Archive { file, inner } => format!("{}/{inner}", file.display()),
        }
    }
}

impl App {
    /// Whether the list shows an archive's entries. Both builds compile this; only the desktop
    /// build can open one.
    pub fn in_archive(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.archive.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Where the window is looking, for the path bar's accessibility label.
    pub fn location_label(&self) -> String {
        self.location().label()
    }

    /// The path bar's crumbs: the folder's parts, then the archive and its folders when one is
    /// open. Each crumb carries where pressing it goes.
    pub fn crumbs(&self) -> Vec<(String, Location)> {
        let mut out = Vec::new();
        let mut acc = PathBuf::new();
        let mut parts = self.cwd.components().peekable();
        while let Some(part) = parts.next() {
            match part {
                Component::Prefix(prefix) => {
                    acc.push(prefix.as_os_str());
                    // A drive prefix alone (`C:`) is drive-relative; with the root that
                    // follows it is the drive's root (`C:\`), and the two read as one crumb.
                    if matches!(parts.peek(), Some(Component::RootDir)) {
                        parts.next();
                        acc.push(std::path::MAIN_SEPARATOR_STR);
                    }
                    out.push((
                        acc.as_os_str().to_string_lossy().into_owned(),
                        Location::Folder(acc.clone()),
                    ));
                }
                Component::RootDir => {
                    acc.push(part.as_os_str());
                    out.push((
                        std::path::MAIN_SEPARATOR.to_string(),
                        Location::Folder(acc.clone()),
                    ));
                }
                other => {
                    acc.push(other.as_os_str());
                    out.push((
                        other.as_os_str().to_string_lossy().into_owned(),
                        Location::Folder(acc.clone()),
                    ));
                }
            }
        }
        if out.is_empty() {
            out.push((
                self.cwd.display().to_string(),
                Location::Folder(self.cwd.clone()),
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(archive) = &self.archive {
            let name = archive
                .file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| archive.file.display().to_string());
            out.push((
                name,
                Location::Archive {
                    file: archive.file.clone(),
                    inner: String::new(),
                },
            ));
            let mut inner = String::new();
            for part in archive.inner.split('/').filter(|part| !part.is_empty()) {
                if !inner.is_empty() {
                    inner.push('/');
                }
                inner.push_str(part);
                out.push((
                    part.to_owned(),
                    Location::Archive {
                        file: archive.file.clone(),
                        inner: inner.clone(),
                    },
                ));
            }
        }
        out
    }

    /// Opens a crumb: a folder, or a folder inside the archive that is open.
    pub fn go_location(&mut self, location: Location) {
        match location {
            Location::Folder(path) => self.navigate(path),
            #[cfg(not(target_arch = "wasm32"))]
            Location::Archive { file, inner } => self.navigate_archive(file, inner),
            #[cfg(target_arch = "wasm32")]
            Location::Archive { .. } => {}
        }
    }

    /// The location the window is showing now.
    pub(super) fn location(&self) -> Location {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(archive) = &self.archive {
            return Location::Archive {
                file: archive.file.clone(),
                inner: archive.inner.clone(),
            };
        }
        Location::Folder(self.cwd.clone())
    }

    /// Shows a location and lists it. `select` names a row chosen and revealed once the read
    /// lands, which is how Up leaves the archive's own row chosen — and centred — in the
    /// folder around it.
    pub(super) fn show(&mut self, location: Location, select: Option<String>) {
        #[cfg(not(target_arch = "wasm32"))]
        let shown = self.location();
        #[cfg(not(target_arch = "wasm32"))]
        let archive = match &location {
            Location::Folder(_) => None,
            Location::Archive { file, inner } => {
                // An archive `show_archive_location` just opened for this step is
                // parked in `self.archive`: take it instead of parsing the file a
                // second time for the same showing.
                if self
                    .archive
                    .as_ref()
                    .is_some_and(|opened| opened.is_showing(file, inner))
                {
                    self.archive.take()
                } else {
                    match super::archive::Archive::open(file.clone(), inner.clone()) {
                        Ok(archive) => Some(archive),
                        Err(error) => {
                            self.error =
                                Some(format!("Couldn’t open “{}”: {error}", file.display()));
                            // The location failed to open, so it is no step of the window's
                            // walk: drop it from the history and leave the cursor on the
                            // location still on screen, wherever that now sits.
                            if self.history.get(self.at) == Some(&location) {
                                self.history.remove(self.at);
                                let nearest = self
                                    .history
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, step)| **step == shown)
                                    .min_by_key(|(index, _)| index.abs_diff(self.at))
                                    .map(|(index, _)| index);
                                self.at = match nearest {
                                    Some(index) => index,
                                    None if self.history.is_empty() => 0,
                                    None => self.at.min(self.history.len() - 1),
                                };
                            }
                            return;
                        }
                    }
                }
            }
        };
        // A reveal, an error banner or a watcher reconcile owed by the folder being left
        // must not land in this one. (The archive failure above returns before this and
        // keeps the error it just raised.)
        self.pending_reveal = None;
        self.error = None;
        self.reconcile_owed = false;
        self.watch_reload_due = None;
        self.watch_reload_first = None;
        // A paste error owed by the folder being left must not land in this one.
        self.deferred_error = None;
        // A drag-out session from the folder being left can have no end left to arrive.
        self.own_drag_out = false;
        self.own_drag_pressed = None;
        self.clear_own_drop_left();
        self.places_at.clear();
        self.drives_at.clear();
        self.ext_drop_row = None;
        self.ext_drop_place = None;
        self.ext_drop_drive = None;
        self.ext_drop_crumb = None;
        self.crumbs_at.clear();
        self.menu = None;
        self.empty_menu = None;
        self.header_menu = None;
        self.place_menu = None;
        self.drive_menu = None;
        self.marquee = None;
        self.file_drag = None;
        self.clear_typeahead();
        self.search.clear();
        self.search_applied.clear();
        self.clear_selection();
        self.listing.reset();
        // A worker sort of the folder being left must not land in this one.
        self.sorter.cancel();
        self.name_at.clear();
        self.pending_select = None;
        self.layout_cut = true;
        match &location {
            Location::Folder(path) => {
                self.watch.retarget_with(path, false);
                self.save_session(|session| session.remember(path));
                self.cwd = path.clone();
            }
            Location::Archive { file, .. } => {
                let folder = file
                    .parent()
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(super::paths::root_dir);
                self.watch.retarget_with(&folder, false);
                self.save_session(|session| session.remember(&folder));
                self.cwd = folder;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.archive = archive;
        }
        // A folder navigation takes a shell sitting at an empty prompt with it, the way the
        // explicit opens do; a declined follow (busy shell, half-typed line, no prompt mark)
        // types nothing and leaves the shell where it is. Archives and their search pseudo-
        // locations are not folders to follow into.
        if let Location::Folder(path) = &location {
            self.term.follow(path);
        }
        self.visit = Default::default();
        self.visit_snapshot = false;
        self.visit_count = None;
        // A shown location is a departure and arrival: forget which folder
        // was last announced, so returning (including out of an archive back
        // to its holding folder, whose reload bypasses `land_scan` while
        // open) speaks its readiness again. Watcher reloads never reach
        // `show`, so same-folder silence is preserved.
        self.announced_folder = None;
        self.pending_select = select.map(|name| (vec![super::entry::row_id(None, &name)], true));
        self.apply_rules();
        self.reload();
    }

    /// Lists the open archive's folder on this thread. The read `show` runs right after
    /// opening is answered from the entries that opening just read; every later read
    /// re-reads the archive, so a change on disk surfaces here as it does for a folder.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn read_archive(
        &mut self,
        keep: Option<String>,
        sort: (String, SortDir),
        folders_first: bool,
    ) -> Option<Scan> {
        let path = self.cwd.clone();
        let archive = self.archive.as_mut()?;
        let error = archive.refresh_unless_fresh().err();
        let file = archive.file.display().to_string();
        // Unsorted, on purpose: `apply_scan` routes these through `sort_entries`, so a big
        // archive's name sort runs on the worker instead of this frame.
        let entries = archive.listing();
        Some(Scan {
            path,
            entries,
            error: error.map(|error| format!("Couldn’t re-read “{file}”: {error}")),
            archived: true,
            keep,
            sort,
            folders_first,
            sorted: false,
            placeholder: false,
            partial: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Location;
    use crate::app::App;
    use crate::settings::Settings;
    use std::fs;

    #[test]
    fn the_location_label_is_the_location_itself() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open_with(dir.path().to_path_buf(), Settings::default());
        assert_eq!(app.location_label(), app.location().label());
    }

    #[test]
    fn crumbs_walk_from_the_root_to_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open_with(dir.path().to_path_buf(), Settings::default());
        let crumbs = app.crumbs();
        let root = dir.path().ancestors().last().unwrap();
        assert_eq!(crumbs[0].1, Location::Folder(root.to_path_buf()));
        assert_eq!(
            crumbs.last().map(|(name, _)| name.as_str()),
            dir.path().file_name().and_then(|name| name.to_str())
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_prefix_crumb_is_the_drive_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::open_with(dir.path().to_path_buf(), Settings::default());
        app.cwd = std::path::PathBuf::from("C:\\Users");
        let crumbs = app.crumbs();
        assert_eq!(crumbs[0].0, "C:\\");
        assert_eq!(
            crumbs[0].1,
            Location::Folder(std::path::PathBuf::from("C:\\"))
        );
        assert_eq!(crumbs[1].0, "Users");
    }

    #[test]
    fn showing_a_location_clears_the_reveal_error_and_reconcile_owed_by_the_folder_left_behind() {
        let root = std::env::temp_dir().join(format!("sheath-show-clears-{}", std::process::id()));
        let alpha = root.join("alpha");
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(&alpha).unwrap();
        let mut app = App::open_with(root.clone(), Settings::default());
        app.settle_scan();
        app.pending_reveal = Some("f:notes.md".to_owned());
        app.error = Some("stale banner".to_owned());
        app.reconcile_owed = true;

        app.navigate(alpha);
        assert_eq!(
            app.pending_reveal, None,
            "a reveal owed by the old folder must not scroll the new one"
        );
        assert_eq!(
            app.error, None,
            "the old folder's banner must not show in the new one"
        );
        assert!(
            !app.reconcile_owed,
            "a watcher reconcile owed by the old folder must not fire here"
        );

        app.settle_scan();
        fs::remove_dir_all(&root).ok();
    }
}
