//! The rows a location shows, in the order the window shows them.
//!
//! The Listing is the one owner of the shown set: the rows a read produced, the view order the
//! painters index, the count the path bar reads, and the version Rune keys rows by. A recursive
//! search parks the folder's rows here while its matches are shown.

use super::Entry;
pub(crate) use super::scan::sort_rows;
use super::scan::{Found, contains_folded};
use crate::rules::{EntryRef, Rules};
use rune_kit::SortDir;
use std::collections::BTreeSet;

mod selection;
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
    // The folder's own rows while a recursive search below it replaces the shown set.
    parked: Option<Vec<Entry>>,
    // The ids the window has chosen, the row the inspector shows, and the range's start.
    selection: BTreeSet<String>,
    focused: Option<String>,
    anchor: Option<String>,
    // Bumped by every mutator that can change the selection, its focus or anchor, or the
    // shown rows, so neither cached consumer outlives what it summed or applied: the
    // selection stats never outlive the rows they summed, and a box sweep's cache keys on
    // it, so a change made outside the sweep (select-all behind a held pointer) is not
    // mistaken for the sweep's own result at the next same-cell event. `stats_cache` is a
    // `Cell` because the readers that ask (`phrase_for_count`, the inspector) hold only `&self`.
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

    pub(crate) fn selection_version(&self) -> u64 {
        self.selection_version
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

    pub(crate) fn anchor_index(&self) -> Option<usize> {
        self.position(self.anchor.as_deref()?)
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
        self.prune();
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn reset(&mut self) {
        self.bump_selection();
        self.rows.clear();
        self.order.clear();
        self.parked = None;
        self.total = 0;
        self.truncated = false;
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
        for (index, entry) in self.rows.iter().enumerate() {
            if Self::hidden_with(entry, rules, show_hidden, has_entries, needs_path) {
                continue;
            }
            unhidden += 1;
            if query.is_empty() || searching || contains_folded(&entry.name, query) {
                order.push(index);
            }
        }
        self.order = order;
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

    fn count_unhidden_rows(
        rows: &[Entry],
        rules: &Rules,
        show_hidden: bool,
        has_entries: bool,
        needs_path: bool,
    ) -> usize {
        rows.iter()
            .filter(|entry| !Self::hidden_with(entry, rules, show_hidden, has_entries, needs_path))
            .count()
    }

    // A sort reorders every row; the caller's next `apply` rebuilds the shown order. While a
    // search shows, the rows are its ranked results and the next `apply` replaces them outright,
    // so only the parked rows sort: clearing the query then shows the order the window asks for.
    pub(crate) fn sort(&mut self, sort: &(String, SortDir), folders_first: bool) {
        if let Some(parked) = &mut self.parked {
            sort_rows(parked, &sort.0, sort.1, folders_first);
        } else {
            sort_rows(&mut self.rows, &sort.0, sort.1, folders_first);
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
        permute(&mut self.rows, permutation)
    }

    /// `reorder_rows` for the parked folder rows.
    pub(crate) fn reorder_parked(&mut self, permutation: &[usize]) -> bool {
        match &mut self.parked {
            Some(parked) => permute(parked, permutation),
            None => false,
        }
    }

    /// A fingerprint of everything a sort compares, in row order: whether a worker sort's
    /// snapshot still names the rows on screen when its permutation lands. Equal rows give
    /// an equal fingerprint, and a permutation computed for equal rows sorts these too.
    pub(crate) fn fingerprint(rows: &[Entry]) -> u64 {
        // FNV-1a over the compared fields; cheap, allocation-free, and only ever compared
        // against a fingerprint taken the same way in this process.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |bytes: &[u8]| {
            for &byte in bytes {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        mix(&(rows.len() as u64).to_le_bytes());
        for row in rows {
            mix(row.name.as_bytes());
            mix(&[0xff]);
            mix(row.kind().as_bytes());
            mix(&[0xff, u8::from(row.is_dir)]);
            mix(&row.size.to_le_bytes());
            match row
                .modified
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            {
                Some(during) => {
                    mix(&during.as_secs().to_le_bytes());
                    mix(&during.subsec_nanos().to_le_bytes());
                }
                None => mix(&[0xff]),
            }
        }
        hash
    }

    pub(crate) fn hidden(entry: &Entry, rules: &Rules, show_hidden: bool) -> bool {
        let (has_entries, needs_path) = rules.entry_flags();
        Self::hidden_with(entry, rules, show_hidden, has_entries, needs_path)
    }

    // `has_entries`/`needs_path` are the caller's once-per-pass `entry_flags`: asking per row
    // would rescan every rule for every row. With no entry rules a row hides nothing by rule,
    // and with no path pattern no matcher reads the path, so the empty path stands in for it
    // and the row's path is never turned into a string.
    fn hidden_with(
        entry: &Entry,
        rules: &Rules,
        show_hidden: bool,
        has_entries: bool,
        needs_path: bool,
    ) -> bool {
        if has_entries {
            let path = needs_path.then(|| entry.path.to_string_lossy());
            if let Some(hidden) = rules.hidden(&EntryRef {
                path: path.as_deref().unwrap_or(""),
                name: &entry.name,
                is_dir: entry.is_dir,
            }) {
                return hidden;
            }
        }
        !show_hidden && entry.hidden()
    }
}

/// Reorders `rows` so the row at each new position is the one `permutation` names from the
/// old order. The permutation is fully checked before any row moves, so a bad one (see
/// [`Listing::reorder_rows`]) changes nothing.
fn permute(rows: &mut Vec<Entry>, permutation: &[usize]) -> bool {
    if rows.len() != permutation.len() {
        return false;
    }
    let mut seen = vec![false; rows.len()];
    for &index in permutation {
        if index >= rows.len() || seen[index] {
            return false;
        }
        seen[index] = true;
    }
    let mut taken: Vec<Option<Entry>> = rows.drain(..).map(Some).collect();
    rows.extend(
        permutation
            .iter()
            .map(|&index| taken[index].take().expect("the permutation was checked")),
    );
    true
}
