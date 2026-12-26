//! Sheath's own KDL files, and the OPFS behind them.
//!
//! Settings, keybinds, views, session and places live in the demo home, but between visits OPFS
//! keeps them: `hydrate` reads them before the window opens, and every write to one of them goes
//! back out to the browser.

use super::browser;
use super::state;
use super::{CONFIG_DIR, STATE_DIR, with};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Sheath's own files, which OPFS keeps between visits.
const PERSISTED: [&str; 5] = [
    "config.kdl",
    "keybinds.kdl",
    "views.kdl",
    "session.kdl",
    "places.kdl",
];

thread_local! {
    /// Why OPFS could not restore a persisted file this visit, so reads report the failure
    /// instead of treating the file as missing.
    static FAILED: RefCell<BTreeMap<PathBuf, String>> = const { RefCell::new(BTreeMap::new()) };
}

fn persisted_dir(name: &str) -> &'static str {
    match name {
        "config.kdl" | "keybinds.kdl" => CONFIG_DIR,
        _ => STATE_DIR,
    }
}

/// Reads the KDL files OPFS kept from the last visit into the tree, before the window opens.
pub async fn hydrate() {
    let loaded = browser::load(&PERSISTED).await;
    for (name, result) in PERSISTED.iter().zip(loaded) {
        let path = Path::new(persisted_dir(name)).join(name);
        FAILED.with(|failed| failed.borrow_mut().remove(&path));
        match result {
            Ok(Some(content)) => with(|tree| tree.put(path, content)),
            Ok(None) => {}
            Err(error) => {
                state::fail(error.clone());
                FAILED.with(|failed| failed.borrow_mut().insert(path, error));
            }
        }
    }
}

/// Why OPFS could not restore a persisted file, if its read failed this visit.
pub(super) fn failed(path: &Path) -> Option<String> {
    FAILED.with(|failed| failed.borrow().get(path).cloned())
}

/// The OPFS name a path saves under, when it is one of Sheath's own files.
fn opfs_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if !PERSISTED.contains(&name) {
        return None;
    }
    let parent = path.parent()?;
    (parent == Path::new(persisted_dir(name))).then(|| name.to_owned())
}

/// Saves a copy of one of Sheath's own files, so the next visit starts where this one left off.
pub(super) fn persist(path: &Path, content: &[u8]) {
    let Some(name) = opfs_name(path) else {
        return;
    };
    FAILED.with(|failed| failed.borrow_mut().remove(path));
    browser::save(&name, content, state::opfs_done);
}

/// Drops the saved copy of a file the tree no longer holds.
pub(super) fn forget(path: &Path) {
    if let Some(name) = opfs_name(path) {
        FAILED.with(|failed| failed.borrow_mut().remove(path));
        browser::remove(&name, state::opfs_done);
    }
}

/// Clears failed-restore entries below `dir` and drops their saved copies, for a folder
/// removed from the tree.
pub(super) fn forget_failed(dir: &Path) {
    let failed: Vec<PathBuf> = FAILED.with(|failed| {
        failed
            .borrow()
            .keys()
            .filter(|path| path.starts_with(dir))
            .cloned()
            .collect()
    });
    for path in failed {
        forget(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_persisted_names_in_their_own_folders_are_stored() {
        assert_eq!(
            opfs_name(Path::new("/home/you/.config/sheath/config.kdl")).as_deref(),
            Some("config.kdl")
        );
        assert_eq!(
            opfs_name(Path::new("/home/you/.local/state/sheath/views.kdl")).as_deref(),
            Some("views.kdl")
        );
        assert_eq!(
            opfs_name(Path::new("/home/you/.config/sheath/config.kdl.v2")),
            None,
            "a versioned key is not itself a persisted file"
        );
        assert_eq!(
            opfs_name(Path::new("/home/you/.config/sheath/views.kdl")),
            None,
            "a persisted name in the wrong folder is not stored"
        );
        assert_eq!(
            opfs_name(Path::new("/home/you/.config/sheath/other.kdl")),
            None
        );
        assert_eq!(
            opfs_name(Path::new("/home/you/.config/sheath/.config.kdl")),
            None
        );
    }
}
