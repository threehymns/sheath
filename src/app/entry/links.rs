//! A link's own dates, for a target that reports none of its own. Only the
//! fallback in `super::Entry::build` and the inspector's on-demand created
//! date ask, and only on a platform that has links. One stat serves both:
//! on a filesystem without birth times both dates fall back, and asking for
//! each separately would stat the link twice.

use std::path::Path;
use std::time::SystemTime;

#[cfg(not(target_arch = "wasm32"))]
use crate::vfs as fs;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn link_dates(path: &Path) -> (Option<SystemTime>, Option<SystemTime>) {
    match fs::symlink_metadata(path) {
        Ok(meta) => (meta.modified().ok(), meta.created().ok()),
        Err(_) => (None, None),
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn link_dates(_path: &Path) -> (Option<SystemTime>, Option<SystemTime>) {
    (None, None)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::Entry;

    #[test]
    fn a_link_row_shows_its_targets_fields_and_a_dangling_link_still_lists() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("folder")).unwrap();
        std::fs::write(dir.path().join("real.txt"), "12345").unwrap();
        std::os::unix::fs::symlink("real.txt", dir.path().join("filelink")).unwrap();
        std::os::unix::fs::symlink("folder", dir.path().join("dirlink")).unwrap();
        std::os::unix::fs::symlink("nowhere", dir.path().join("deadlink")).unwrap();
        let rows: std::collections::HashMap<String, Entry> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|item| Entry::read(&item))
            .map(|entry| (entry.name.clone(), entry))
            .collect();
        let filelink = &rows["filelink"];
        assert!(filelink.is_symlink && !filelink.is_dir);
        assert_eq!(filelink.size, 5);
        let dirlink = &rows["dirlink"];
        assert!(dirlink.is_symlink && dirlink.is_dir);
        let deadlink = &rows["deadlink"];
        assert!(deadlink.is_symlink && !deadlink.is_dir);
    }
}
