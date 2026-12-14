//! How the shown rows are chosen: toggling, ranges, and the prune a reload applies.

use super::{Listing, SelectMode};
use std::collections::{BTreeSet, HashSet};

impl Listing {
    pub(crate) fn toggle(&mut self, id: &str) {
        if !self.selection.remove(id) {
            self.selection.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
        self.bump_selection_version();
    }

    pub(crate) fn select_only(&mut self, id: &str) {
        self.selection.clear();
        self.selection.insert(id.to_owned());
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
        self.bump_selection_version();
    }

    pub(crate) fn focus(&mut self, id: &str) {
        self.focused = Some(id.to_owned());
        self.bump_selection_version();
    }

    pub(crate) fn set_anchor(&mut self, id: &str) {
        self.anchor = Some(id.to_owned());
        self.bump_selection_version();
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
        self.focused = None;
        self.bump_selection_version();
    }

    pub(crate) fn collapse(&mut self) {
        let Some(id) = self.focused.clone() else {
            return;
        };
        self.selection.clear();
        if self.is_shown(&id) {
            self.selection.insert(id.clone());
        }
        self.anchor = Some(id);
        self.bump_selection_version();
    }

    pub(crate) fn select_all(&mut self) {
        self.selection = (0..self.len())
            .filter_map(|index| self.row_id(index).map(str::to_owned))
            .collect();
        self.anchor = match self
            .focused
            .clone()
            .filter(|id| self.selection.contains(id))
        {
            Some(id) => Some(id),
            None => self.selection.iter().next().cloned(),
        };
        self.bump_selection_version();
    }

    pub(crate) fn invert(&mut self) {
        let shown: Vec<String> = (0..self.len())
            .filter_map(|index| self.row_id(index).map(str::to_owned))
            .collect();
        self.selection = shown
            .into_iter()
            .filter(|id| !self.selection.contains(id))
            .collect();
        let keep = self
            .focused
            .clone()
            .filter(|id| self.selection.contains(id));
        match keep.or_else(|| self.selection.iter().next().cloned()) {
            Some(id) => {
                self.anchor = Some(id.clone());
                self.focused = Some(id);
            }
            None => self.clear_selection(),
        }
        self.bump_selection_version();
    }

    pub(crate) fn replace_selection(&mut self, ids: BTreeSet<String>) {
        let shown: BTreeSet<String> = (0..self.len())
            .filter_map(|index| self.row_id(index).map(str::to_owned))
            .collect();
        self.selection = ids.into_iter().filter(|id| shown.contains(id)).collect();
        self.bump_selection_version();
        if self.selection.is_empty() {
            self.anchor = None;
            self.focused = None;
            return;
        }
        let first = self.selected_ids().first().cloned();
        self.anchor = first.clone();
        self.focused = first;
    }

    // A box sweep gathers its ids from the shown rows and keeps the focus it had when that row
    // is still swept. The anchor is where a shift range starts, not part of the sweep.
    pub(crate) fn set_selection(&mut self, ids: BTreeSet<String>) {
        self.selection = ids;
        self.bump_selection_version();
        if self.selection.is_empty() {
            self.focused = None;
            return;
        }
        if self
            .focused
            .as_deref()
            .is_none_or(|id| !self.selection.contains(id))
        {
            self.focused = self.selected_ids().first().cloned();
        }
    }

    pub(crate) fn click(&mut self, index: usize, mode: SelectMode) {
        let Some(id) = self.row_id(index).map(str::to_owned) else {
            if matches!(mode, SelectMode::Replace) {
                self.clear_selection();
            }
            return;
        };
        self.bump_selection_version();
        match mode {
            SelectMode::Replace => {
                self.selection.clear();
                self.selection.insert(id.clone());
                self.anchor = Some(id.clone());
            }
            SelectMode::Toggle => self.toggle(&id),
            SelectMode::Extend => {
                // A first Shift-click is where the range starts, not a one-row range that the
                // next Shift-click cannot extend.
                self.anchor.get_or_insert_with(|| id.clone());
                self.selection = self.range_to(index);
            }
            SelectMode::ExtendToggle => {
                self.anchor.get_or_insert_with(|| id.clone());
                let range = self.range_to(index);
                self.selection.extend(range);
            }
        }
        self.focused = Some(id.clone());
        if !self.selection.contains(&id)
            && let Some(next) = self.nearest_selected(index)
        {
            self.focused = Some(next);
        }
    }

    fn range_to(&self, index: usize) -> BTreeSet<String> {
        let from = self.anchor_index().unwrap_or(index);
        let (a, b) = (from.min(index), from.max(index));
        (a..=b)
            .filter_map(|i| self.row_id(i).map(str::to_owned))
            .collect()
    }

    fn nearest_selected(&self, index: usize) -> Option<String> {
        self.order
            .iter()
            .enumerate()
            .filter(|(_, row)| self.selection.contains(&self.rows[**row].id))
            .min_by_key(|(at, _)| at.abs_diff(index))
            .map(|(_, row)| self.rows[*row].id.clone())
    }

    pub(super) fn prune(&mut self) {
        if self.selection.is_empty() && self.anchor.is_none() && self.focused.is_none() {
            return;
        }
        // Borrow the two row fields directly: a method call here would borrow all of `self` and
        // fight the selection's mutable borrow.
        let rows = &self.rows;
        let order = &self.order;
        // A big selection gets a set once; scanning the view for every selected id would make
        // a select-all prune quadratic.
        let shown: Option<HashSet<&str>> = (self.selection.len() > 8)
            .then(|| order.iter().map(|&row| rows[row].id.as_str()).collect());
        let is_shown = |id: &str| match &shown {
            Some(shown) => shown.contains(id),
            None => order.iter().any(|&row| rows[row].id == id),
        };
        let selection_before = self.selection.len();
        let anchor_before = self.anchor.clone();
        let focused_before = self.focused.clone();
        self.selection.retain(|id| is_shown(id));
        if self.anchor.as_deref().is_some_and(|id| !is_shown(id)) {
            self.anchor = None;
        }
        if self.focused.as_deref().is_some_and(|id| !is_shown(id)) {
            self.focused = None;
        }
        if selection_before != self.selection.len()
            || anchor_before != self.anchor
            || focused_before != self.focused
        {
            self.bump_selection_version();
        }
    }
}
