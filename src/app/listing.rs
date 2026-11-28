//! The rows a location shows, in the order the window shows them.
//!
//! The Listing is the one owner of the shown set: the rows a read produced, the view order the
//! painters index, the count the path bar reads, and the version Rune keys rows by. A recursive
//! search parks the folder's rows here while its matches are shown.

use super::Entry;
use super::scan::{contains_folded, sort_rows};
use crate::rules::{EntryRef, Rules};
use rune_kit::SortDir;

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
}

impl Listing {
    pub(crate) fn len(&self) -> usize {
        self.order.len()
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

    // A read landing for the current location: every row is a candidate until `apply` filters it.
    pub(crate) fn adopt(&mut self, rows: Vec<Entry>) {
        self.rows = rows;
        self.order = (0..self.rows.len()).collect();
        self.total = self.rows.len();
        self.truncated = false;
    }

    // A search swap hands over a whole row set without ending the search.
    pub(crate) fn set_rows(&mut self, rows: Vec<Entry>) {
        self.rows = rows;
        self.order = (0..self.rows.len()).collect();
    }

    // A search takes the folder's rows out from under the window until its matches are ready.
    pub(crate) fn take_rows(&mut self) -> Vec<Entry> {
        self.order.clear();
        std::mem::take(&mut self.rows)
    }

    pub(crate) fn reset(&mut self) {
        self.rows.clear();
        self.order.clear();
        self.total = 0;
        self.truncated = false;
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated;
    }

    // Rebuilds the shown order from the query and the visibility policy. `searching` says the
    // rows are already matches, so only their visibility needs a second look.
    pub(crate) fn apply(
        &mut self,
        query: &str,
        searching: bool,
        total: usize,
        rules: &Rules,
        show_hidden: bool,
    ) {
        let mut order = Vec::with_capacity(self.rows.len());
        for (index, entry) in self.rows.iter().enumerate() {
            if Self::hidden(entry, rules, show_hidden) {
                continue;
            }
            if query.is_empty() || searching || contains_folded(&entry.name, query) {
                order.push(index);
            }
        }
        self.order = order;
        self.total = total;
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn count_unhidden(&self, rules: &Rules, show_hidden: bool) -> usize {
        self.rows
            .iter()
            .filter(|entry| !Self::hidden(entry, rules, show_hidden))
            .count()
    }

    // A sort reorders every row; the caller's next `apply` rebuilds the shown order.
    pub(crate) fn sort(&mut self, sort: &(String, SortDir), folders_first: bool) {
        sort_rows(&mut self.rows, &sort.0, sort.1, folders_first);
        self.order = (0..self.rows.len()).collect();
    }

    pub(crate) fn hidden(entry: &Entry, rules: &Rules, show_hidden: bool) -> bool {
        // A folder with no entry rules hides nothing by rule, and turning every row's path into a
        // string to look for one costs more than the rest of the filter does.
        if rules.has_entries() {
            let path = entry.path.to_string_lossy();
            if let Some(hidden) = rules.hidden(&EntryRef {
                path: &path,
                name: &entry.name,
                is_dir: entry.is_dir,
            }) {
                return hidden;
            }
        }
        !show_hidden && entry.hidden()
    }

    // The migration's read seam for code that still indexes the old fields.
    pub(crate) fn rows(&self) -> &[Entry] {
        &self.rows
    }

    pub(crate) fn order(&self) -> &[usize] {
        &self.order
    }
}
