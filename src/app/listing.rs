//! The rows a location shows, in the order the window shows them.
//!
//! The Listing is the one owner of the shown set: the rows a read produced, the view order the
//! painters index, the count the path bar reads, and the version Rune keys rows by. A recursive
//! search parks the folder's rows here while its matches are shown.

mod helpers;

use super::Entry;
pub(crate) use super::scan::sort_rows;
use super::scan::{Found, contains_folded};
use crate::rules::Rules;
use helpers::permute;
use rune_kit::SortDir;
use std::collections::{BTreeSet, HashSet};

mod stats;

#[derive(Clone, Copy)]
pub(crate) enum SelectMode {
    Replace,
    Toggle,
    Extend,
    ExtendToggle,
}

#[derive(Default)]
pub(crate) struct Listing {
    // Every row the read produced, in the order it arrived.
    rows: Vec<Entry>,
    // The rows the window shows, as indices into `rows`, in view order.
    order: Vec<usize>,
    // Entries no rule or setting hides, whatever the search shows; the path bar's count.
    total: usize,
    // The walk stopped before the folders ran out, so the match count is a floor.
    truncated: bool,
    // Bumped whenever the shown rows or their order change.
    version: u64,
    // Whether the shown ids are all distinct, recomputed on the adopt/apply walks that rebuild
    // the shown rows and cleared by a sort/reorder until the next apply. The delta extend
    // removes ids row by row, so a repeated id would take its duplicate with it: see `extend_to`.
    shown_ids_unique: bool,
    // The folder's own rows while a recursive search below it replaces the shown set.
    parked: Option<Vec<Entry>>,
    // The ids the window has chosen, the row the inspector shows, and the range's start.
    selection: BTreeSet<String>,
    focused: Option<String>,
    anchor: Option<String>,
    // The anchor's last resolved position, rechecked against the anchor id on use.
    anchor_at: Option<usize>,
    // The last extend step: (anchor position, focus position, listing version, selection is
    // exactly the anchor-to-focus range). Any other selection or row change drops it.
    extend: Option<(usize, usize, u64, bool)>,
    // Bumped by every mutator that can change the selection or the shown rows, so the cached
    // selection stats never outlive the rows they summed. `Cell` because the readers that ask
    // (`phrase_for_count`, the inspector) hold only `&self`.
    selection_version: u64,
    stats_cache: std::cell::Cell<Option<(u64, usize, u64)>>,
}

impl Listing {
    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    /// The folder's own row count, hidden ones included: the parked rows while a search shows
    /// its matches. The rules count reads this.
    pub(crate) fn folder_len(&self) -> usize {
        self.parked.as_ref().map_or(self.rows.len(), Vec::len)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub(crate) fn row(&self, index: usize) -> Option<&Entry> {
        self.order.get(index).and_then(|&row| self.rows.get(row))
    }

    pub(crate) fn row_id(&self, index: usize) -> Option<&str> {
        self.row(index).map(|entry| entry.id.as_str())
    }

    pub(crate) fn find(&self, id: &str) -> Option<&Entry> {
        self.rows.iter().find(|entry| entry.id == id)
    }

    pub(crate) fn is_shown(&self, id: &str) -> bool {
        self.order.iter().any(|&row| self.rows[row].id == id)
    }

    pub(crate) fn total(&self) -> usize {
        self.total
    }

    pub(crate) fn truncated(&self) -> bool {
        self.truncated
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn is_searching(&self) -> bool {
        self.parked.is_some()
    }

    pub(crate) fn selection_len(&self) -> usize {
        self.selection.len()
    }

    pub(crate) fn is_selected(&self, id: &str) -> bool {
        self.selection.contains(id)
    }

    pub(crate) fn selected_ids(&self) -> Vec<String> {
        self.order
            .iter()
            .filter_map(|&row| {
                let entry = &self.rows[row];
                self.selection.contains(&entry.id).then(|| entry.id.clone())
            })
            .collect()
    }

    pub(crate) fn selected_rows(&self) -> impl Iterator<Item = &Entry> + '_ {
        self.order.iter().filter_map(move |&row| {
            let entry = &self.rows[row];
            self.selection.contains(&entry.id).then_some(entry)
        })
    }

    pub(crate) fn focused(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    pub(crate) fn selected_index(&self) -> Option<usize> {
        self.position(self.focused.as_deref()?)
    }

    pub(crate) fn anchor_index(&mut self) -> Option<usize> {
        let anchor = self.anchor.as_deref()?;
        // With repeated shown ids the cache may name a later duplicate, not the first.
        if self.shown_ids_unique
            && let Some(at) = self.anchor_at
            && self.row_id(at) == Some(anchor)
        {
            return Some(at);
        }
        let at = self.position(anchor);
        self.anchor_at = at;
        at
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.order.iter().position(|&row| self.rows[row].id == id)
    }

    // A read landing for the current location: every row is a candidate until `apply` filters it.
    pub(crate) fn adopt(&mut self, rows: Vec<Entry>) {
        self.bump_selection();
        if self.parked.is_some() {
            // A read for the folder around a search refreshes the copy the query will restore,
            // not the matches on screen.
            self.parked = Some(rows);
            return;
        }
        self.rows = rows;
        self.order = (0..self.rows.len()).collect();
        self.total = self.rows.len();
        self.truncated = false;
        let mut seen = HashSet::new();
        self.shown_ids_unique = self.rows.iter().all(|entry| seen.insert(entry.id.as_str()));
        self.prune();
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn reset(&mut self) {
        self.extend = None;
        self.bump_selection();
        self.rows.clear();
        self.order.clear();
        self.parked = None;
        self.total = 0;
        self.truncated = false;
        self.shown_ids_unique = true;
        self.selection.clear();
        self.focused = None;
        self.anchor = None;
        self.version = self.version.wrapping_add(1);
    }

    // Rebuilds the shown set from the query. `Some(found)` is a recursive search; the folder's
    // rows move to `parked` on its first query and come back when the query empties. `None` is a
    // folder or archive listing, whose own names still take the query as a filter.
    pub(crate) fn apply(
        &mut self,
        query: &str,
        found: Option<Found>,
        rules: &Rules,
        show_hidden: bool,
    ) {
        self.bump_selection();
        if query.is_empty() {
            if let Some(parked) = self.parked.take() {
                self.rows = parked;
            }
            self.truncated = false;
        } else if let Some(found) = found {
            if self.parked.is_none() {
                self.parked = Some(std::mem::take(&mut self.rows));
            }
            self.rows = found.entries;
            self.truncated = found.truncated;
        } else {
            self.truncated = false;
        }
        let searching = self.parked.is_some();
        let (has_entries, needs_path) = rules.entry_flags();
        let mut order = Vec::with_capacity(self.rows.len());
        // The folder count is the unhidden rows, counted in this same pass: a second walk
        // would re-run every row's rule checks for a number already known here. While
        // searching the count is the parked folder's, which this pass never sees.
        let mut unhidden = 0;
        let mut seen = HashSet::new();
        let mut shown_ids_unique = true;
        for (index, entry) in self.rows.iter().enumerate() {
            if Self::hidden_with(entry, rules, show_hidden, has_entries, needs_path) {
                continue;
            }
            unhidden += 1;
            if query.is_empty() || searching || contains_folded(&entry.name, query) {
                if shown_ids_unique && !seen.insert(entry.id.as_str()) {
                    shown_ids_unique = false;
                }
                order.push(index);
            }
        }
        self.order = order;
        self.shown_ids_unique = shown_ids_unique;
        self.total = if searching {
            Self::count_unhidden_rows(
                self.parked.as_deref().unwrap_or(&[]),
                rules,
                show_hidden,
                has_entries,
                needs_path,
            )
        } else {
            unhidden
        };
        self.prune();
        self.version = self.version.wrapping_add(1);
    }

    // A sort reorders every row; the caller's next `apply` rebuilds the shown order. While a
    // search shows, the rows are its ranked results and the next `apply` replaces them outright,
    // so only the parked rows sort: clearing the query then shows the order the window asks for.
    pub(crate) fn sort(&mut self, sort: &(String, SortDir), folders_first: bool) {
        self.extend = None;
        if let Some(parked) = &mut self.parked {
            sort_rows(parked, &sort.0, sort.1, folders_first);
        } else {
            sort_rows(&mut self.rows, &sort.0, sort.1, folders_first);
            // The caller's next `apply` rebuilds the shown rows and the flag with them.
            self.shown_ids_unique = false;
        }
        self.version = self.version.wrapping_add(1);
    }

    /// Every row the read produced, in the order it arrived: the worker sort snapshots these
    /// to compute a permutation off the UI thread.
    pub(crate) fn rows(&self) -> &[Entry] {
        &self.rows
    }

    /// The folder's own rows while a search parks them, with the same meaning as `rows`.
    pub(crate) fn parked_rows(&self) -> Option<&[Entry]> {
        self.parked.as_deref()
    }

    /// The larger of the shown and parked sets: the count the worker-sort threshold gates on,
    /// since either set holding the folder's rows makes the sort expensive.
    pub(crate) fn sort_len(&self) -> usize {
        self.rows
            .len()
            .max(self.parked.as_ref().map_or(0, Vec::len))
    }

    /// Reorders `rows` by a worker-computed permutation (new order as indices into the old).
    /// Returns false, leaving the rows untouched, when the permutation is not one — wrong
    /// length, an index out of range, or an index twice — so a stale or corrupt answer can
    /// never half-shuffle the listing; the caller sorts synchronously instead.
    pub(crate) fn reorder_rows(&mut self, permutation: &[usize]) -> bool {
        let moved = permute(&mut self.rows, permutation);
        if moved {
            self.extend = None;
            self.shown_ids_unique = false;
        }
        moved
    }

    /// `reorder_rows` for the parked folder rows.
    pub(crate) fn reorder_parked(&mut self, permutation: &[usize]) -> bool {
        let moved = match &mut self.parked {
            Some(parked) => permute(parked, permutation),
            None => false,
        };
        if moved {
            self.extend = None;
        }
        moved
    }

    pub(crate) fn toggle(&mut self, id: &str) {
        self.extend = None;
        self.bump_selection();
        if !self.selection.remove(id) {
            self.selection.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn select_only(&mut self, id: &str) {
        self.extend = None;
        self.bump_selection();
        self.selection.clear();
        self.selection.insert(id.to_owned());
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn focus(&mut self, id: &str) {
        self.extend = None;
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn set_anchor(&mut self, id: &str) {
        self.extend = None;
        self.anchor = Some(id.to_owned());
    }

    pub(crate) fn clear_selection(&mut self) {
        self.extend = None;
        self.bump_selection();
        self.selection.clear();
        self.anchor = None;
        self.focused = None;
    }

    pub(crate) fn collapse(&mut self) {
        self.extend = None;
        let Some(id) = self.focused.clone() else {
            return;
        };
        self.bump_selection();
        self.selection.clear();
        if self.is_shown(&id) {
            self.selection.insert(id.clone());
        }
        self.anchor = Some(id);
    }

    pub(crate) fn select_all(&mut self) {
        self.extend = None;
        self.bump_selection();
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
    }

    pub(crate) fn invert(&mut self) {
        self.extend = None;
        self.bump_selection();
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
    }

    pub(crate) fn replace_selection(&mut self, ids: BTreeSet<String>) {
        self.extend = None;
        self.bump_selection();
        let shown: BTreeSet<String> = (0..self.len())
            .filter_map(|index| self.row_id(index).map(str::to_owned))
            .collect();
        self.selection = ids.into_iter().filter(|id| shown.contains(id)).collect();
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
        self.extend = None;
        self.bump_selection();
        self.selection = ids;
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
        self.bump_selection();
        let Some(id) = self.row_id(index).map(str::to_owned) else {
            if matches!(mode, SelectMode::Replace) {
                self.clear_selection();
            }
            return;
        };
        match mode {
            SelectMode::Replace => {
                self.extend = None;
                self.selection.clear();
                self.selection.insert(id.clone());
                self.anchor = Some(id.clone());
            }
            SelectMode::Toggle => self.toggle(&id),
            SelectMode::Extend | SelectMode::ExtendToggle => {
                // A first Shift-click is where the range starts, not a one-row range that the
                // next Shift-click cannot extend.
                self.anchor.get_or_insert_with(|| id.clone());
                let toggle = matches!(mode, SelectMode::ExtendToggle);
                self.extend_to(index, toggle);
            }
        }
        self.focused = Some(id.clone());
        if !self.selection.contains(&id)
            && let Some(next) = self.nearest_selected(index)
        {
            self.focused = Some(next);
        }
    }

    // One Extend/ExtendToggle step to `index`. A chained step (same anchor and listing version,
    // focus still at the last step's row, and the selection exactly that range for Extend)
    // inserts or removes only the rows whose range membership flips between the old and new
    // focus; any break rebuilds the range once and chains from there. Repeated shown ids also
    // break the chain, so duplicates keep the rebuild above instead of the delta.
    fn extend_to(&mut self, index: usize, toggle: bool) {
        let anchor = self.anchor_index().unwrap_or(index);
        let chained = self.extend.filter(|&(at, prev, version, exact)| {
            version == self.version
                && at == anchor
                && (exact || toggle)
                && self.shown_ids_unique
                && self.row_id(prev) == self.focused.as_deref()
        });
        match chained {
            Some((_, prev, _, _)) => {
                let between =
                    |end: usize, at: usize| (anchor.min(end)..=anchor.max(end)).contains(&at);
                for at in prev.min(index)..=prev.max(index) {
                    if at == anchor {
                        continue;
                    }
                    let (was, now) = (between(prev, at), between(index, at));
                    match (was, now) {
                        (false, true) => {
                            if let Some(row) = self.row_id(at) {
                                let row = row.to_owned();
                                self.selection.insert(row);
                            }
                        }
                        (true, false) if !toggle => {
                            if let Some(row) = self.row_id(at) {
                                let row = row.to_owned();
                                self.selection.remove(&row);
                            }
                        }
                        _ => {}
                    }
                }
            }
            None => {
                let range = self.range_to(index);
                if toggle {
                    self.selection.extend(range);
                } else {
                    self.selection = range;
                }
            }
        }
        self.extend = Some((anchor, index, self.version, !toggle));
    }

    fn range_to(&mut self, index: usize) -> BTreeSet<String> {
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

    fn prune(&mut self) {
        // `adopt`/`apply` rebuilt the shown rows: no extend step chains across them.
        self.extend = None;
        if self.selection.is_empty() && self.anchor.is_none() && self.focused.is_none() {
            return;
        }
        self.bump_selection();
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
        self.selection.retain(|id| is_shown(id));
        if self.anchor.as_deref().is_some_and(|id| !is_shown(id)) {
            self.anchor = None;
        }
        if self.focused.as_deref().is_some_and(|id| !is_shown(id)) {
            self.focused = None;
        }
    }
}
