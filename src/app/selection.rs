use crate::app::App;
use rune::time::Instant;
use rune::{Mods, PointerPress, Tx};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::listing::SelectMode;
use super::paths::open_external;
use super::preview::{Finished, preview_pixels};
use super::scan::starts_with_folded;

use super::*;

impl App {
    pub fn select_id(&mut self, id: &str) {
        self.listing.select_only(id);
        self.previewed = None;
        self.sync_focus();
    }

    pub fn clear_selection(&mut self) {
        self.listing.clear_selection();
        self.previewed = None;
        self.preview = None;
        self.preview_image = None;
        self.preview_error = None;
        self.previews.cancel();
        self.sizer.cancel();
        self.reads.cancel();
        self.folder_size = None;
    }

    pub fn calculate_folder_size(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if !entry.is_dir {
            return;
        }
        let path = entry.path.clone();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(&path) {
            self.folder_size = self.archive_size(&inner);
            self.sizer.cancel();
            return;
        }
        self.sizer.request(&path);
    }

    /// A finished walk, if the folder it measured is still the one chosen.
    pub(crate) fn land_folder_size(&mut self, tx: &mut Tx) -> bool {
        let Some(total) = self.sizer.take() else {
            return false;
        };
        if self
            .selected_entry()
            .is_none_or(|entry| entry.path != total.path)
        {
            return false;
        }
        self.folder_size = Some((total.bytes, total.items));
        // Say the size once, at the landing: the inspector's text changing is the only
        // sign otherwise, and `take` spends the walk so this cannot repeat per frame.
        // The words mirror the inspector's row, floor included.
        if let Some(entry) = self.selected_entry() {
            let name = entry.name.clone();
            let size = crate::format::size(total.bytes);
            let size = if self.folder_size_incomplete() {
                format!("at least {size}")
            } else {
                size
            };
            tx.announce(
                format!("{name} size ready: {size} · {} items", total.items),
                rune::LiveRegion::Polite,
            );
        }
        true
    }

    /// Wait for the walk, then take its answer. Tests only: a window lands sizes in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_size(&mut self) -> bool {
        self.wait_out(|| self.sizer.is_pending(), "the folder's size");
        self.land_folder_size(&mut Tx::default())
    }

    /// Waits for a background answer, for the tests that read it in the same test. A worker that
    /// never answers fails the test instead of hanging the whole run.
    #[cfg(test)]
    fn wait_out(&self, pending: impl Fn() -> bool, what: &str) {
        for _ in 0..2_000 {
            if !pending() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("{what} did not finish in two seconds");
    }

    pub(super) fn focus_id(&mut self, id: &str) {
        // A refresh focuses the row it already had. Keep the finished answer on screen while the
        // new read runs, so a reload does not flash "Reading…" over a preview that has not
        // changed; a selection that moves to another row still starts on its placeholder.
        let kept = (self.listing.focused() == Some(id))
            .then(|| self.preview.take())
            .flatten()
            .filter(|preview| !preview.pending());
        self.listing.focus(id);
        self.previewed = None;
        self.sync_focus_keeping(kept);
    }

    /// Bring the preview and folder size in line with the Listing's focused row. A mutation that
    /// left the same row focused costs nothing.
    pub(crate) fn sync_focus(&mut self) {
        self.sync_focus_keeping(None);
    }

    fn sync_focus_keeping(&mut self, kept: Option<Preview>) {
        let focus = self.listing.focused().map(str::to_owned);
        if kept.is_none() && focus == self.previewed {
            return;
        }
        self.previewed = focus.clone();
        self.sizer.cancel();
        // A read for the row before this refresh must not land over the preview this one keeps.
        self.reads.cancel();
        self.folder_size = None;
        let found = focus
            .as_deref()
            .and_then(|id| self.listing.find(id))
            .map(|e| {
                (
                    e.path.clone(),
                    e.modified,
                    e.is_dir,
                    e.size,
                    e.is_image,
                    e.is_apk,
                )
            });
        let fresh = match (&found, focus.as_deref()) {
            (Some((path, _, is_dir, _, is_image, is_apk)), Some(id)) => {
                self.row_preview(id, path, *is_dir, *is_image, *is_apk)
            }
            _ => None,
        };
        self.preview = match kept {
            Some(kept) if fresh.as_ref().is_some_and(Preview::pending) => Some(kept),
            _ => fresh,
        };
        self.preview_error = None;
        let scale = self.image_scale();
        self.preview_image = match (&self.preview, &found) {
            (Some(Preview::Image), Some((path, modified, _, size, _, _))) => {
                let (path, modified, size) = (path.clone(), *modified, *size);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    match self.archive_inner(&path) {
                        Some(inner) => match self.archived_picture(&path, &inner, modified, size) {
                            Ok(image) => image,
                            Err(error) => {
                                self.preview_error = Some(error);
                                None
                            }
                        },
                        None => self.previews.request(&path, modified, size, scale),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.previews.request(&path, modified, size, scale)
                }
            }
            _ => {
                self.previews.cancel();
                None
            }
        };
    }

    /// Re-asks for the selected picture at the current device scale, keeping any picture
    /// already on screen until the new-resolution decode lands.
    pub(super) fn refresh_preview_for_scale(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if !(entry.is_image || entry.is_apk) {
            return;
        }
        let (path, modified, size) = (entry.path.clone(), entry.modified, entry.size);
        let scale = self.image_scale();
        self.previews.cancel();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(&path) {
            match self.archived_picture(&path, &inner, modified, size) {
                Ok(Some(image)) => self.preview_image = Some(image),
                Ok(None) => {}
                Err(error) => {
                    self.preview_image = None;
                    self.preview_error = Some(error);
                }
            }
            return;
        }
        if let Some(image) = self.previews.request(&path, modified, size, scale) {
            self.preview_image = Some(image);
        }
    }

    /// The preview a row starts with. Reading a folder or a file means touching the disk, and a
    /// drive that has gone to sleep answers that in seconds, so the read is asked for on a worker
    /// and lands in `land_read`; the pane says "Counting…" or "Reading…" until then. An archive's
    /// folder counts are already in memory, a picture's bytes are decoded on the preview
    /// worker, and a text entry is read on the reader worker like a file on disk.
    fn row_preview(
        &mut self,
        id: &str,
        path: &Path,
        is_dir: bool,
        is_image: bool,
        is_apk: bool,
    ) -> Option<Preview> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(inner) = self.archive_inner(path) {
            if is_dir || is_image || is_apk {
                return self.archived_preview(&inner, is_dir, is_image, is_apk);
            }
            return match self.archived_text_source(&inner) {
                Some((file, source, size)) => {
                    self.reads.read_archived(id, file, source, size);
                    Some(Preview::Reading)
                }
                None => None,
            };
        }
        if is_dir {
            self.reads.count(id, path.to_path_buf());
            return Some(Preview::Folder(None));
        }
        // An APK's preview is its launcher icon, decoded like a picture's from its bytes.
        if is_image || is_apk {
            return Some(Preview::Image);
        }
        self.reads.read(id, path.to_path_buf());
        Some(Preview::Reading)
    }

    /// Takes a preview when the read lands, dropping an answer for a row the window has already
    /// left.
    pub(super) fn land_read(&mut self) -> bool {
        let Some(read) = self.reads.take() else {
            return false;
        };
        if self.listing.focused() != Some(read.id.as_str()) {
            return false;
        }
        self.preview = read.preview;
        true
    }

    /// Waits for the read a selection started, for the tests that look at the preview in the
    /// same test. A window lands it in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_read(&mut self) {
        self.wait_out(|| self.reads.is_pending(), "the preview");
        self.land_read();
    }

    /// A finished preview, if it is still the picture on screen. It arrives decoded and mipped,
    /// so the frame that lands it can draw it straight away.
    pub(crate) fn land_preview(&mut self) -> bool {
        let Some(finished) = self.previews.take() else {
            return false;
        };
        // The answer must be for the file now on screen, as it stands now: same path, edit
        // time, size, and device scale. A size of 0 is the web build's unknown-size sentinel —
        // the browser's decoded answers carry no size — so only there is the size left
        // unchecked.
        let scale = self.image_scale();
        let pixels = preview_pixels(scale);
        let still_current = self.selected_entry().is_some_and(|entry| {
            entry.path == finished.key.path
                && entry.modified == finished.key.modified
                && (finished.key.size == 0 || entry.size == finished.key.size)
                && finished.key.pixels == pixels
                && finished.key.scale == scale
        });
        if !still_current {
            return false;
        }
        let Finished { key, image, error } = finished;
        match image {
            Some(image) => {
                self.preview_error = None;
                self.preview_image = Some(image.clone());
                self.previews.remember(key, image);
            }
            None => {
                if let Some(error) = error {
                    self.preview_image = None;
                    self.preview_error = Some(error);
                } else {
                    // Nothing was set (a decode asked for before a cache
                    // was attached, on a path `request_opt` does not cover):
                    // landing it asks for no redraw.
                    return false;
                }
            }
        }
        true
    }

    /// Wait for the worker, then take its answer. Tests only: a window lands previews in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_preview(&mut self) -> bool {
        self.sync_image_scale();
        self.wait_out(|| self.previews.is_pending(), "the picture");
        self.land_preview()
    }

    /// Wait for the preview worker without landing its answer, for tests that inspect whether
    /// `land_preview` accepts it.
    #[cfg(test)]
    pub(crate) fn wait_preview(&self) {
        self.wait_out(|| self.previews.is_pending(), "the picture");
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        let id = self.listing.focused()?;
        self.listing.find(id)
    }

    pub fn entry_name(&self, id: &str) -> Option<&str> {
        self.listing.find(id).map(|entry| entry.name.as_str())
    }

    pub fn is_selected(&self, id: &str) -> bool {
        self.listing.is_selected(id)
    }

    pub fn selected_ids(&self) -> Vec<String> {
        self.listing.selected_ids()
    }

    pub fn selection_len(&self) -> usize {
        self.listing.selection_len()
    }

    pub fn selection_stats(&self) -> (usize, u64) {
        self.listing.selection_stats()
    }

    #[cfg(test)]
    pub fn selection_folders(&self) -> usize {
        self.selection_stats().0
    }

    #[cfg(test)]
    pub fn selection_size(&self) -> u64 {
        self.selection_stats().1
    }

    pub fn collapse_selection(&mut self) {
        self.listing.collapse();
        self.sync_focus();
    }

    pub fn clear_typeahead(&mut self) {
        self.typeahead.clear();
        self.typeahead_at = None;
    }

    pub fn typeahead_select(&mut self, typed: &str, tx: &mut Tx) -> bool {
        let now = Instant::now();
        let fresh = self
            .typeahead_at
            .is_none_or(|at| now.duration_since(at) > Duration::from_millis(900));
        if fresh {
            self.typeahead.clear();
        }
        self.typeahead_at = Some(now);
        self.typeahead.push_str(&typed.to_lowercase());
        let buffer = self.typeahead.clone();
        let repeated = buffer
            .chars()
            .next()
            .is_some_and(|first| buffer.chars().all(|c| c == first));
        let query = if repeated {
            buffer.chars().next().map(String::from).unwrap_or_default()
        } else {
            buffer.clone()
        };
        let skip = if repeated {
            buffer.chars().count() - 1
        } else {
            0
        };
        let matches: Vec<usize> = (0..self.listing.len())
            .filter(|&i| {
                self.listing
                    .row(i)
                    .is_some_and(|entry| starts_with_folded(&entry.name, &query))
            })
            .collect();
        let Some(&index) = matches.get(skip % matches.len().max(1)) else {
            return false;
        };
        let Some(id) = self.listing.row_id(index).map(str::to_owned) else {
            return false;
        };
        self.select_id(&id);
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_center_in_instant("files-table", key);
        }
        true
    }

    pub fn select_all(&mut self) {
        self.listing.select_all();
        self.sync_focus();
    }

    pub fn deselect_all(&mut self) {
        self.clear_selection();
    }

    pub fn invert_selection(&mut self) {
        self.listing.invert();
        self.sync_focus();
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.listing.selected_index()
    }

    pub(super) fn row_id(&self, index: usize) -> Option<String> {
        self.listing.row_id(index).map(str::to_owned)
    }

    pub fn click_row(&mut self, index: usize, mods: Mods, tx: &mut Tx) {
        self.select_at(index, mods);
        self.pick_adopt_selection();
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_into_view_in("files-table", key);
        }
    }

    fn select_at(&mut self, index: usize, mods: Mods) {
        let toggle = mods.cmd || mods.ctrl;
        let mode = if mods.shift {
            if toggle {
                SelectMode::ExtendToggle
            } else {
                SelectMode::Extend
            }
        } else if toggle {
            SelectMode::Toggle
        } else {
            SelectMode::Replace
        };
        self.listing.click(index, mode);
        self.sync_focus();
    }

    pub fn move_selection(&mut self, delta: isize, mods: Mods, tx: &mut Tx) {
        if self.listing.is_empty() {
            return;
        }
        let last = self.listing.len() - 1;
        let index = match self.selected_index() {
            Some(i) => (i as isize + delta).clamp(0, last as isize) as usize,
            None if delta > 0 => 0,
            None => last,
        };
        self.select_visible(index, mods, tx);
    }

    /// Rows that fit in the viewport at `row_height`, for PageUp and PageDown: a page is
    /// what is on screen, not a fixed count. Ten rows when the viewport has not been laid
    /// out yet (its height is still zero), as those keys behaved before.
    pub fn page_rows(&self, row_height: f32) -> isize {
        let height = self.rows_view[3];
        if height > 0.0 && row_height > 0.0 {
            ((height / row_height).floor() as isize).max(1)
        } else {
            10
        }
    }

    /// Moves the focused tile by whole rows in the grid. Up and Down — and paging, which
    /// moves whole pages of rows — keep their column, settling on the nearest tile that
    /// exists in the row they land in, because the last row may be short. Left and Right
    /// use the list's tile-by-tile move, which crosses row edges instead of clamping.
    pub fn move_selection_grid(&mut self, drow: isize, mods: Mods, tx: &mut Tx) {
        if self.listing.is_empty() {
            return;
        }
        let columns = self.grid_columns().max(1) as isize;
        let len = self.listing.len() as isize;
        let Some(index) = self.selected_index() else {
            // Nothing focused yet: moving down lands on the first tile, moving up on the
            // last, as a list's first arrow key does.
            let index = if drow < 0 { (len - 1) as usize } else { 0 };
            self.select_visible(index, mods, tx);
            return;
        };
        let index = index as isize;
        let last_row = (len - 1) / columns;
        let row = (index / columns + drow).clamp(0, last_row);
        let start = row * columns;
        let in_row = columns.min(len - start);
        let col = (index % columns).min(in_row - 1);
        self.select_visible((start + col) as usize, mods, tx);
    }

    pub fn select_edge(&mut self, last: bool, mods: Mods, tx: &mut Tx) {
        if self.listing.is_empty() {
            return;
        }
        self.select_visible(if last { self.listing.len() - 1 } else { 0 }, mods, tx);
    }

    fn select_visible(&mut self, index: usize, mods: Mods, tx: &mut Tx) {
        self.select_at(index, mods);
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_center_in_instant("files-table", key);
        }
    }

    pub fn open_selected(&mut self) {
        let Some(id) = self.listing.focused().map(str::to_owned) else {
            return;
        };
        self.open_id(&id);
    }

    pub fn open_id(&mut self, id: &str) {
        let Some(entry) = self.listing.find(id) else {
            return;
        };
        let (path, is_dir) = (entry.path.clone(), entry.is_dir);
        // A picker opens folders, because a file dialog cannot return one; a file is the answer
        // — except in a folder picker, where a file is never the thing being chosen.
        if self.pick.is_some() {
            if is_dir {
                self.navigate(path);
            } else if !self
                .pick
                .as_ref()
                .is_some_and(|pick| pick.mode == super::pick::Mode::Folder)
            {
                self.ask_accept();
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.open_archived_entry(&path, is_dir) {
            return;
        }
        if is_dir {
            self.navigate(path);
        } else if let Err(err) = open_external(&path) {
            self.error = Some(err);
        }
    }

    /// Opens the row a double click hit: in an Open picker that file is the answer itself, even
    /// when the field still holds a path typed before the click. Enter keeps answering the
    /// field, and the other picker modes keep their own answer.
    pub fn activate_id(&mut self, id: &str) {
        if self
            .pick
            .as_ref()
            .is_some_and(|pick| pick.mode == super::pick::Mode::Open)
        {
            let Some(entry) = self.listing.find(id) else {
                return;
            };
            let (path, is_dir, matches) =
                (entry.path.clone(), entry.is_dir, self.pick_matches(entry));
            if is_dir {
                self.navigate(path);
            } else if matches {
                self.ask_accept_path(&path);
            }
            return;
        }
        self.open_id(id);
    }

    pub fn open_row_menu(&mut self, index: usize, at: PointerPress) {
        let Some(id) = self.listing.row_id(index).map(str::to_owned) else {
            self.menu = None;
            return;
        };
        if !(self.listing.selection_len() > 1 && self.listing.is_selected(&id)) {
            self.listing.select_only(&id);
        } else {
            self.listing.focus(&id);
            self.listing.set_anchor(&id);
        }
        self.sync_focus();
        self.menu = Some(at);
        if self.config.nautilus_extensions && !self.in_archive() {
            let targets: Vec<PathBuf> = self
                .selected_ids()
                .iter()
                .filter_map(|id| self.entry_snapshot(id).map(|(path, _, _)| path))
                .collect();
            self.nautilus.open_files(&targets, &self.cwd);
        } else {
            self.nautilus.close();
        }
    }

    pub fn row_menu_at(&mut self, at: PointerPress) {
        let view = self.rows_view;
        let inside = view[0] <= at.x
            && at.x <= view[0] + view[2]
            && view[1] <= at.y
            && at.y <= view[1] + view[3];
        match self.index_at_window((at.x, at.y)).filter(|_| inside) {
            Some(index) => {
                self.empty_menu = None;
                self.open_row_menu(index, at);
            }
            // The space past the last row belongs to the folder, not to a row.
            None if inside => {
                self.menu = None;
                self.empty_menu = Some(at);
                if self.config.nautilus_extensions && !self.in_archive() {
                    self.nautilus.open_folder(&self.cwd);
                } else {
                    self.nautilus.close();
                }
            }
            None => {
                self.menu = None;
                self.empty_menu = None;
            }
        }
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
        self.nautilus.close();
    }

    pub fn close_empty_menu(&mut self) {
        self.empty_menu = None;
        self.nautilus.close();
    }

    pub fn activate_nautilus(&mut self, index: usize) {
        if let Err(err) = self.nautilus.activate(index) {
            self.report_nautilus(err);
        }
    }

    /// Keeps the extension and Scripts menu's items and columns ready for what is on screen,
    /// and lands the host's answers.
    pub(super) fn poll_nautilus(&mut self, tx: &mut Tx) -> bool {
        let mut redraw = false;
        if self.config.nautilus_extensions && !self.in_archive() {
            self.nautilus_host.ensure_started();
            if let Some(notice) = self.nautilus_host.take_notice() {
                self.report_nautilus(notice);
                redraw = true;
            }
            if self.nautilus_host.take_update() {
                self.nautilus.refresh();
                self.nautilus_attributes.stop();
                redraw = true;
            }
            let targets: Vec<PathBuf> = self
                .selected_ids()
                .iter()
                .filter_map(|id| self.entry_snapshot(id).map(|(path, _, _)| path))
                .collect();
            self.nautilus.preload(&targets, &self.cwd);
            self.nautilus_columns.preload();
            self.preload_nautilus_attributes();
        } else {
            self.nautilus.stop();
            self.nautilus_columns.stop();
            self.nautilus_attributes.stop();
            self.nautilus_host.stop();
        }
        if self.nautilus.land_scripts() {
            redraw = true;
        }
        if let Some(result) = self.nautilus.land_activation() {
            redraw = true;
            if let Err(err) = result {
                self.report_nautilus(err);
            }
        }
        if let Some(result) = self.nautilus.land() {
            redraw = true;
            if let Err(err) = result {
                self.report_nautilus(err);
            }
        }
        if let Some(result) = self.nautilus_columns.land() {
            redraw = true;
            if let Err(err) = result {
                self.report_nautilus(err);
            }
        }
        if let Some(result) = self.nautilus_attributes.land() {
            redraw = true;
            if let Err(err) = result {
                self.report_nautilus(err);
            }
        }
        let retry = [
            self.nautilus_columns.retry_in(),
            self.nautilus_attributes.retry_in(),
        ]
        .into_iter()
        .flatten()
        .min();
        if let Some(wait) = retry {
            tx.wake_after_key(super::scrolling::NAUTILUS_RETRY_WAKE, wait);
        } else {
            tx.cancel_wake(super::scrolling::NAUTILUS_RETRY_WAKE);
        }
        redraw
    }

    /// Asks for the attributes the extension columns show, for every row in the view.
    fn preload_nautilus_attributes(&mut self) {
        let attributes: Vec<String> = self
            .nautilus_columns
            .columns()
            .iter()
            .map(|column| column.attribute.clone())
            .collect();
        if attributes.is_empty() {
            self.nautilus_attributes.stop();
            return;
        }
        let paths: Vec<PathBuf> = (0..self.listing.len())
            .filter_map(|index| self.listing.row(index))
            .map(|entry| entry.path.clone())
            .collect();
        let listing = self.listing.version();
        self.nautilus_attributes
            .preload(&attributes, &paths, listing);
    }

    /// How much of a row the extension columns take, so the name cell ends before them.
    pub fn extension_columns_width(&self) -> f32 {
        self.nautilus_columns.columns().len() as f32 * crate::nautilus::COLUMN_WIDTH
    }

    /// Says why turning the setting on cannot help yet, so the switch is not silently inert.
    pub fn check_nautilus(&mut self) {
        if !crate::nautilus::supported() {
            self.report_nautilus("Nautilus extensions are only available on Linux.".into());
            return;
        }
        let extensions = crate::nautilus::installed();
        let scripts = crate::nautilus::installed_scripts();
        if extensions > 0 && crate::nautilus::python().is_none() {
            self.report_nautilus(
                if scripts > 0 {
                    "Nautilus extensions need python3 on the PATH; Scripts still work."
                } else {
                    "Nautilus extensions need python3 on the PATH."
                }
                .into(),
            );
        } else if extensions == 0 && scripts == 0 {
            self.report_nautilus(
                "No Nautilus extensions or Scripts were found in the usual folders.".into(),
            );
        }
    }

    /// One toast per kind of problem, refreshed rather than stacked.
    fn report_nautilus(&mut self, detail: String) {
        self.show_notice(Notice::new(
            "nautilus-extensions",
            "Nautilus extensions and Scripts".into(),
            detail.clone(),
            detail,
        ));
    }

    pub(super) fn entry_snapshot(&self, id: &str) -> Option<(PathBuf, String, bool)> {
        self.listing
            .find(id)
            .map(|entry| (entry.path.clone(), entry.name.clone(), entry.is_dir))
    }
}
