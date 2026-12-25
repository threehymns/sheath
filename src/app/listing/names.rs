//! The selected names a confirmation sheet lists, snapshotted when the sheet opens so
//! painting it never rescans the listing per selected row.

use super::Listing;

impl Listing {
    /// The first five selected names in view order plus how many more follow, gathered in
    /// one walk of the shown rows. The trash and delete sheets snapshot this when they
    /// open, so painting them never rescans the listing per selected row.
    pub(crate) fn selected_names_snapshot(&self) -> String {
        let mut shown: Vec<&str> = Vec::new();
        let mut count = 0usize;
        for entry in self.selected_rows() {
            count += 1;
            if shown.len() < 5 {
                shown.push(&entry.name);
            }
        }
        let mut text = shown.join("\n");
        if count > shown.len() {
            text.push_str(&format!("\nand {} more", count - shown.len()));
        }
        text
    }
}
