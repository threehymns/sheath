//! The rows a location shows, in the order the window shows them.
//!
//! The Listing is the one owner of the shown set: the rows a read produced, the view order the
//! painters index, the count the path bar reads, and the version Rune keys rows by. A recursive
//! search parks the folder's rows here while its matches are shown.

use super::Entry;
pub(crate) use super::scan::sort_rows;
use super::scan::{Found, contains_folded};
use crate::rules::{EntryPlan, EntryRef, Rules};
use rune_kit::SortDir;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

mod names;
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
    // Bumped by every mutator that can change the selection or the shown rows, so the cached
    // selection stats never outlive the rows they summed. `Cell` because the readers that ask
    // (`phrase_for_count`, the inspector) hold only `&self`.
    selection_version: u64,
    stats_cache: std::cell::Cell<Option<(u64, usize, u64)>>,
    // Bumped whenever `rows` itself changes, so the id lookup table below never answers
    // from a row set it was built for.
    rows_version: u64,
    // The id-to-row table behind `find`, built once repeated lookups make it worth its
    // build; see `IdIndex`.
    ids: RefCell<IdIndex>,
}

/// The id-to-row lookup table behind [`Listing::find`].
///
/// One lookup scans the rows. Only a loop over many ids — a multi-selection's sheet actions,
/// its name list, batch resolution — repays building a table, so `lookups` counts scans since
/// `rows` last changed and the table is built once that count crosses [`ID_INDEX_AFTER`]. The
/// table stores hashes only: a collision falls back to the exact scan, so it can never change
/// which row an id answers.
#[derive(Default)]
struct IdIndex {
    rows_version: u64,
    lookups: u32,
    map: Option<HashMap<u64, usize>>,
}

// Scans before building the lookup table. A batch loop crosses it within its first rows; a
// view build that asks once per frame stays on the plain scan until enough frames have passed
// for the table to repay its build.
const ID_INDEX_AFTER: u32 = 32;
// Below this row count the table costs more than the scans it replaces.
const ID_INDEX_MIN_ROWS: usize = 128;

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
        {
            let mut index = self.ids.borrow_mut();
            if index.rows_version != self.rows_version {
                index.rows_version = self.rows_version;
                index.lookups = 0;
                index.map = None;
            }
            if let Some(map) = &index.map {
                return lookup_id(&self.rows, map, id);
            }
            index.lookups = index.lookups.saturating_add(1);
            if index.lookups >= ID_INDEX_AFTER && self.rows.len() >= ID_INDEX_MIN_ROWS {
                let map = build_id_index(&self.rows);
                let found = lookup_id(&self.rows, &map, id);
                index.map = Some(map);
                return found;
            }
        }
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
        self.selected_rows().map(|entry| entry.id.clone()).collect()
    }

    pub(crate) fn first_selected_id(&self) -> Option<String> {
        self.selected_rows().next().map(|entry| entry.id.clone())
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
        self.rows_version = self.rows_version.wrapping_add(1);
        self.order = (0..self.rows.len()).collect();
        self.total = self.rows.len();
        self.truncated = false;
        self.prune();
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn reset(&mut self) {
        self.bump_selection();
        self.rows.clear();
        self.rows_version = self.rows_version.wrapping_add(1);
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
        self.rows_version = self.rows_version.wrapping_add(1);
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
        let plan = rules.entry_plan();
        let needs_path = plan.needs_path();
        let mut order = Vec::with_capacity(self.rows.len());
        // The folder count is the unhidden rows, counted in this same pass: a second walk
        // would re-run every row's rule checks for a number already known here. While
        // searching the count is the parked folder's, which this pass never sees.
        let mut unhidden = 0;
        for (index, entry) in self.rows.iter().enumerate() {
            if Self::hidden_with(entry, rules, &plan, show_hidden, needs_path) {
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
                &plan,
                show_hidden,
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
        plan: &EntryPlan,
        show_hidden: bool,
        needs_path: bool,
    ) -> usize {
        rows.iter()
            .filter(|entry| !Self::hidden_with(entry, rules, plan, show_hidden, needs_path))
            .count()
    }

    // A sort reorders every row; the caller's next `apply` rebuilds the shown order. While a
    // search shows, the rows are its ranked results and the next `apply` replaces them outright,
    // so only the parked rows sort: clearing the query then shows the order the window asks for.
    pub(crate) fn sort(&mut self, sort: &(String, SortDir), folders_first: bool) {
        if let Some(parked) = &mut self.parked {
            sort_rows(parked, &sort.0, sort.1, folders_first);
            self.version = self.version.wrapping_add(1);
        } else {
            self.sort_shown(sort, folders_first);
        }
    }

    /// Sorts the shown rows themselves, whatever set they are: the worker-sort fallback for
    /// the set a permutation failed to reorder.
    pub(crate) fn sort_shown(&mut self, sort: &(String, SortDir), folders_first: bool) {
        sort_rows(&mut self.rows, &sort.0, sort.1, folders_first);
        self.rows_version = self.rows_version.wrapping_add(1);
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
        let reordered = permute(&mut self.rows, permutation);
        if reordered {
            self.rows_version = self.rows_version.wrapping_add(1);
        }
        reordered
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
            match row.modified {
                Some(time) => match time.duration_since(std::time::UNIX_EPOCH) {
                    Ok(during) => {
                        mix(&[1]);
                        mix(&during.as_secs().to_le_bytes());
                        mix(&during.subsec_nanos().to_le_bytes());
                    }
                    Err(before) => {
                        let before = before.duration();
                        mix(&[2]);
                        mix(&before.as_secs().to_le_bytes());
                        mix(&before.subsec_nanos().to_le_bytes());
                    }
                },
                None => mix(&[0]),
            }
        }
        hash
    }

    pub(crate) fn toggle(&mut self, id: &str) {
        self.bump_selection();
        if !self.selection.remove(id) {
            self.selection.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn select_only(&mut self, id: &str) {
        self.bump_selection();
        self.selection.clear();
        self.selection.insert(id.to_owned());
        self.anchor = Some(id.to_owned());
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn focus(&mut self, id: &str) {
        self.focused = Some(id.to_owned());
    }

    pub(crate) fn set_anchor(&mut self, id: &str) {
        self.anchor = Some(id.to_owned());
    }

    pub(crate) fn clear_selection(&mut self) {
        self.bump_selection();
        self.selection.clear();
        self.anchor = None;
        self.focused = None;
    }

    pub(crate) fn collapse(&mut self) {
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
        let first = self.first_selected_id();
        self.anchor = first.clone();
        self.focused = first;
    }

    // A box sweep gathers its ids from the shown rows and keeps the focus it had when that row
    // is still swept. The anchor is where a shift range starts, not part of the sweep.
    pub(crate) fn set_selection(&mut self, ids: BTreeSet<String>) {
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
            self.focused = self.first_selected_id();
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

    fn prune(&mut self) {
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

    // `plan`/`needs_path` are the caller's once-per-pass entry plan: asking per row would
    // rescan every rule for every row. With no active entry rules a row hides nothing by
    // rule, and with no path pattern no matcher reads the path, so the empty path stands in
    // for it and the row's path is never turned into a string.
    fn hidden_with(
        entry: &Entry,
        rules: &Rules,
        plan: &EntryPlan,
        show_hidden: bool,
        needs_path: bool,
    ) -> bool {
        if plan.has_entries() {
            let path = needs_path.then(|| entry.path.to_string_lossy());
            if let Some(hidden) = plan.hidden(
                rules,
                &EntryRef {
                    path: path.as_deref().unwrap_or(""),
                    name: &entry.name,
                    is_dir: entry.is_dir,
                },
            ) {
                return hidden;
            }
        }
        !show_hidden && entry.hidden()
    }
}

/// FNV-1a over a row id: cheap enough to build the table from a whole folder's ids and to
/// hash every lookup without allocating.
fn id_hash(id: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in id.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The row index for each id hash, keeping the first row for a repeated hash, as the linear
/// scan kept the first match.
fn build_id_index(rows: &[Entry]) -> HashMap<u64, usize> {
    let mut map = HashMap::with_capacity(rows.len());
    for (index, entry) in rows.iter().enumerate() {
        map.entry(id_hash(&entry.id)).or_insert(index);
    }
    map
}

/// The row named `id` through the hash table, with an exact id check: a hash collision (or a
/// repeated id) takes the same exact scan the table replaced, so the answer is always the
/// first row whose id equals `id`.
fn lookup_id<'a>(rows: &'a [Entry], map: &HashMap<u64, usize>, id: &str) -> Option<&'a Entry> {
    if let Some(&index) = map.get(&id_hash(id))
        && let Some(entry) = rows.get(index)
        && entry.id == id
    {
        return Some(entry);
    }
    rows.iter().find(|entry| entry.id == id)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn the_fingerprint_tells_a_pre_epoch_time_from_no_time() {
        let mut none = Entry::fixture("notes.txt", false);
        none.modified = None;
        let mut before = Entry::fixture("notes.txt", false);
        before.modified = Some(UNIX_EPOCH - Duration::from_secs(60));
        let mut epoch = Entry::fixture("notes.txt", false);
        epoch.modified = Some(UNIX_EPOCH);
        let none = Listing::fingerprint(&[none]);
        let before = Listing::fingerprint(&[before]);
        let epoch = Listing::fingerprint(&[epoch]);
        assert_ne!(none, before);
        assert_ne!(before, epoch);
        assert_ne!(none, epoch);
    }
}
