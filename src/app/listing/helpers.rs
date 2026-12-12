//! Row-set helpers the Listing shares with its callers: the sort fingerprint, the checked
//! permutation, and the rule check that decides whether a row is hidden.

use super::Listing;
use crate::app::Entry;
use crate::rules::{EntryRef, Rules};

impl Listing {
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

    pub(super) fn count_unhidden_rows(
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

    // `has_entries`/`needs_path` are the caller's once-per-pass `entry_flags`: asking per row
    // would rescan every rule for every row. With no entry rules a row hides nothing by rule,
    // and with no path pattern no matcher reads the path, so the empty path stands in for it
    // and the row's path is never turned into a string.
    pub(super) fn hidden_with(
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
pub(super) fn permute(rows: &mut Vec<Entry>, permutation: &[usize]) -> bool {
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
