//! The selection's folder count and file bytes, summed in one pass and cached per selection
//! version: the inspector and the path-bar phrase ask on every view build, so a 20,000-row
//! folder with two rows chosen paid the scan three or four times a frame for a sum that had
//! not changed since the last one.

use super::Listing;

impl Listing {
    /// Bumped whenever the selected rows or their order can change.
    pub(crate) fn selection_version(&self) -> u64 {
        self.selection_version
    }

    /// (folders, file bytes) over the shown selected rows. The first ask after a selection
    /// change pays the one pass this replaces three or four of; the builds between changes
    /// read the cache.
    pub(crate) fn selection_stats(&self) -> (usize, u64) {
        if let Some((version, folders, bytes)) = self.stats_cache.get()
            && version == self.selection_version
        {
            return (folders, bytes);
        }
        let (mut folders, mut bytes) = (0usize, 0u64);
        for entry in self.selected_rows() {
            if entry.is_dir {
                folders += 1;
            } else {
                bytes += entry.size;
            }
        }
        self.stats_cache
            .set(Some((self.selection_version, folders, bytes)));
        (folders, bytes)
    }

    pub(super) fn bump_selection(&mut self) {
        self.selection_version = self.selection_version.wrapping_add(1);
        self.stats_cache.set(None);
    }
}
