use crate::app::App;
use rune::time::Instant;
use rune::{Mods, PointerPress, Tx};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use super::entry::read_preview;
use super::paths::open_external;
use super::preview::Finished;
use super::scan::starts_with_folded;

use super::*;

impl App {
    pub fn select_id(&mut self, id: &str) {
        self.selection.clear();
        self.selection.insert(id.to_owned());
        self.anchor = Some(id.to_owned());
        self.focus_id(id);
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
        self.selected = None;
        self.preview = None;
        self.preview_image = None;
        self.preview_error = None;
        self.previews.cancel();
        self.sizer.cancel();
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
    pub(crate) fn land_folder_size(&mut self) -> bool {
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
        true
    }

    /// Wait for the walk, then take its answer. Tests only: a window lands sizes in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_size(&mut self) -> bool {
        while self.sizer.is_pending() {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.land_folder_size()
    }

    pub(super) fn focus_id(&mut self, id: &str) {
        self.selected = Some(id.to_owned());
        self.sizer.cancel();
        self.folder_size = None;
        let found = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| (e.path.clone(), e.modified, e.is_dir));
        self.preview = match &found {
            Some((path, _, is_dir)) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    match self.archive_inner(path) {
                        Some(inner) => self.archived_preview(&inner, *is_dir),
                        None => read_preview(path, *is_dir),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    read_preview(path, *is_dir)
                }
            }
            None => None,
        };
        self.preview_error = None;
        self.preview_image = match (&self.preview, &found) {
            (Some(Preview::Image), Some((path, modified, _))) => {
                let (path, modified) = (path.clone(), *modified);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    match self.archive_inner(&path) {
                        Some(inner) => match self.archived_picture(&path, &inner, modified) {
                            Ok(image) => image,
                            Err(error) => {
                                self.preview_error = Some(error);
                                None
                            }
                        },
                        None => self.previews.request(&path, modified),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.previews.request(&path, modified)
                }
            }
            _ => {
                self.previews.cancel();
                None
            }
        };
    }

    /// A finished preview, if it is still the picture on screen. It arrives decoded and mipped,
    /// so the frame that lands it can draw it straight away.
    pub(crate) fn land_preview(&mut self) -> bool {
        let Some(finished) = self.previews.take() else {
            return false;
        };
        if self
            .selected_entry()
            .is_none_or(|entry| entry.path != finished.key.path)
        {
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
                }
            }
        }
        true
    }

    /// Wait for the worker, then take its answer. Tests only: a window lands previews in `poll`.
    #[cfg(test)]
    pub(crate) fn settle_preview(&mut self) -> bool {
        while self.previews.is_pending() {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.land_preview()
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        let id = self.selected.as_deref()?;
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn entry_name(&self, id: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.name.as_str())
    }

    pub fn is_selected(&self, id: &str) -> bool {
        self.selection.contains(id)
    }

    pub fn selected_ids(&self) -> Vec<String> {
        self.visible
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .filter(|id| self.selection.contains(id))
            .collect()
    }

    pub fn selection_len(&self) -> usize {
        self.selection.len()
    }

    pub fn selection_folders(&self) -> usize {
        self.selected_ids()
            .iter()
            .filter_map(|id| self.entries.iter().find(|entry| &entry.id == id))
            .filter(|entry| entry.is_dir)
            .count()
    }

    pub fn selection_size(&self) -> u64 {
        self.selected_ids()
            .iter()
            .filter_map(|id| self.entries.iter().find(|entry| &entry.id == id))
            .filter(|entry| !entry.is_dir)
            .map(|entry| entry.size)
            .sum()
    }

    pub fn collapse_selection(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.selection.clear();
        if self.is_visible(&id) {
            self.selection.insert(id.clone());
        }
        self.anchor = Some(id);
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
        let matches: Vec<usize> = (0..self.visible.len())
            .filter(|&i| starts_with_folded(&self.entries[self.visible[i]].name, &query))
            .collect();
        let Some(&index) = matches.get(skip % matches.len().max(1)) else {
            return false;
        };
        let Some(id) = self.row_id(index) else {
            return false;
        };
        self.select_id(&id);
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_into_view_in("files-table", key);
        }
        true
    }

    pub fn select_all(&mut self) {
        self.selection = self
            .visible
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .collect();
        if let Some(id) = self
            .selected
            .clone()
            .filter(|id| self.selection.contains(id))
        {
            self.anchor = Some(id);
        } else {
            self.anchor = self.selection.iter().next().cloned();
        }
    }

    pub fn deselect_all(&mut self) {
        self.clear_selection();
    }

    pub fn invert_selection(&mut self) {
        let visible: Vec<String> = self
            .visible
            .iter()
            .map(|&i| self.entries[i].id.clone())
            .collect();
        self.selection = visible
            .into_iter()
            .filter(|id| !self.selection.contains(id))
            .collect();
        let keep = self
            .selected
            .clone()
            .filter(|id| self.selection.contains(id));
        match keep.or_else(|| self.selection.iter().next().cloned()) {
            Some(id) => {
                self.anchor = Some(id.clone());
                self.focus_id(&id);
            }
            None => self.clear_selection(),
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected.as_deref()?;
        self.visible.iter().position(|&i| self.entries[i].id == id)
    }

    pub(super) fn row_id(&self, index: usize) -> Option<String> {
        self.visible.get(index).map(|&i| self.entries[i].id.clone())
    }

    pub(super) fn anchor_index(&self) -> Option<usize> {
        let id = self.anchor.as_deref()?;
        self.visible.iter().position(|&i| self.entries[i].id == id)
    }

    fn range_to(&self, index: usize) -> BTreeSet<String> {
        let from = self.anchor_index().unwrap_or(index);
        let (a, b) = (from.min(index), from.max(index));
        (a..=b)
            .filter_map(|i| self.visible.get(i).map(|&i| self.entries[i].id.clone()))
            .collect()
    }

    pub fn click_row(&mut self, index: usize, mods: Mods, tx: &mut Tx) {
        let Some(id) = self.row_id(index) else {
            if !mods.shift && !(mods.cmd || mods.ctrl) {
                self.clear_selection();
            }
            return;
        };
        let toggle = mods.cmd || mods.ctrl;
        if mods.shift {
            let range = self.range_to(index);
            if toggle {
                self.selection.extend(range);
            } else {
                self.selection = range;
            }
        } else if toggle {
            if !self.selection.remove(&id) {
                self.selection.insert(id.clone());
            }
            self.anchor = Some(id.clone());
        } else {
            self.selection.clear();
            self.selection.insert(id.clone());
            self.anchor = Some(id.clone());
        }
        self.focus_id(&id);
        if !self.selection.contains(&id)
            && let Some(next) = self.nearest_selected(index)
        {
            self.focus_id(&next);
        }
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_into_view_in("files-table", key);
        }
    }

    fn nearest_selected(&self, index: usize) -> Option<String> {
        self.visible
            .iter()
            .enumerate()
            .filter(|(_, i)| self.selection.contains(&self.entries[**i].id))
            .min_by_key(|(at, _)| at.abs_diff(index))
            .map(|(_, i)| self.entries[*i].id.clone())
    }

    pub fn move_selection(&mut self, delta: isize, mods: Mods, tx: &mut Tx) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        let index = match self.selected_index() {
            Some(i) => (i as isize + delta).clamp(0, last as isize) as usize,
            None if delta > 0 => 0,
            None => last,
        };
        self.select_visible(index, mods, tx);
    }

    pub fn select_edge(&mut self, last: bool, mods: Mods, tx: &mut Tx) {
        if self.visible.is_empty() {
            return;
        }
        self.select_visible(if last { self.visible.len() - 1 } else { 0 }, mods, tx);
    }

    fn select_visible(&mut self, index: usize, mods: Mods, tx: &mut Tx) {
        let Some(id) = self.row_id(index) else {
            return;
        };
        if mods.shift {
            let range = self.range_to(index);
            if mods.cmd || mods.ctrl {
                self.selection.extend(range);
            } else {
                self.selection = range;
            }
        } else {
            self.selection.clear();
            self.selection.insert(id.clone());
            self.anchor = Some(id.clone());
        }
        self.focus_id(&id);
        if let Some(key) = self.scroll_key(index) {
            tx.scroll_into_view_in("files-table", key);
        }
    }

    pub fn open_selected(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.open_id(&id);
    }

    pub fn open_id(&mut self, id: &str) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id) else {
            return;
        };
        let (path, is_dir) = (entry.path.clone(), entry.is_dir);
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

    pub fn reveal_selected(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some((path, _, _)) = self.entry_snapshot(&id) else {
            return;
        };
        if let Err(err) = super::paths::reveal_external(&path) {
            self.error = Some(err);
        }
    }

    pub fn open_row_menu(&mut self, index: usize, at: PointerPress) {
        let Some(id) = self.row_id(index) else {
            self.menu = None;
            return;
        };
        if !(self.selection.len() > 1 && self.selection.contains(&id)) {
            self.selection.clear();
            self.selection.insert(id.clone());
        }
        self.anchor = Some(id.clone());
        self.focus_id(&id);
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
    pub(super) fn poll_nautilus(&mut self) -> bool {
        let mut redraw = false;
        if self.config.nautilus_extensions && !self.in_archive() {
            self.nautilus_host.ensure_started();
            if self.nautilus_host.take_update() {
                self.nautilus.refresh();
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
        let paths: Vec<PathBuf> = self
            .visible
            .iter()
            .filter_map(|&index| self.entries.get(index))
            .map(|entry| entry.path.clone())
            .collect();
        self.nautilus_attributes.preload(&attributes, &paths);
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
        const FILE: &str = "nautilus-extensions";
        if let Some(notice) = self.notices.iter_mut().find(|notice| notice.file == FILE) {
            notice.detail = detail.clone();
            notice.report = detail;
            notice.shown = Instant::now();
            return;
        }
        self.notices.push(Notice::new(
            FILE,
            "Nautilus extensions and Scripts".into(),
            detail.clone(),
            detail,
        ));
    }

    pub(super) fn entry_snapshot(&self, id: &str) -> Option<(PathBuf, String, bool)> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| (entry.path.clone(), entry.name.clone(), entry.is_dir))
    }
}
