//! The submenus open in the context menu, kept with the menu's items.

use std::collections::BTreeSet;

/// The open submenus of one menu, by the parent item's index.
#[derive(Default)]
pub(super) struct OpenSubmenus(BTreeSet<usize>);

impl OpenSubmenus {
    pub(super) fn is_open(&self, index: usize) -> bool {
        self.0.contains(&index)
    }

    pub(super) fn set(&mut self, index: usize, open: bool) {
        if open {
            self.0.insert(index);
        } else {
            self.0.remove(&index);
        }
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}
