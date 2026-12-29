use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::host::Host;
use super::menu::Answer;
use super::scripts;

/// Puts the Scripts after extension items already in hand.
pub(super) fn combine(mut items: Vec<Item>, script_items: Vec<Item>) -> Vec<Item> {
    scripts::append(&mut items, script_items);
    items
}

/// The item at one of the host's preorder positions, submenus included.
pub(super) fn find_item(items: &[Item], index: usize) -> Option<&Item> {
    for item in items {
        if item.index == index {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, index) {
            return Some(found);
        }
    }
    None
}

/// One item in the Nautilus menu: an extension's, or one of the user's Scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The extension file behind an extension item, the Script's own path, or empty for a
    /// Script subfolder.
    pub extension: PathBuf,
    /// The name the extension gave the item; a Script's name is its file name.
    pub name: String,
    /// The original bytes of that name, so activation compares it without loss.
    pub name_bytes: Vec<u8>,
    pub label: String,
    /// Whether the extension left the item enabled. A disabled item is shown but cannot run.
    pub sensitive: bool,
    /// The Script this item runs, when it is one; extension items and Script subfolders leave
    /// it empty.
    pub script: Option<PathBuf>,
    /// The resolved file identity the Script offered, so a click runs the approved target.
    pub(super) script_stamp: Option<scripts::ScriptStamp>,
    /// The item's place in the menu's preorder, which is what `activate` is given.
    pub index: usize,
    /// The provider's place in its extension and the item's place in that provider's flattened
    /// menu, so activation finds the same item even when names repeat.
    pub provider: usize,
    pub position: usize,
    /// The host's opaque identity for the exact item it offered.
    pub token: String,
    /// The items of its submenu, empty for a leaf.
    pub children: Vec<Item>,
}

/// A menu click bound to the item the menu drew and the selection it was drawn for.
/// `Menu::activate` refuses it when either changed, so a rebuild cannot run another action
/// under the same index.
#[derive(Clone, Debug)]
pub struct Click {
    pub(super) item: Item,
    pub(super) ask: Ask,
}

/// What a menu was asked about: the chosen files, or the folder whose background it is for.
/// It doubles as the request's key, so an answer shows only for the menu that asked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    Files {
        targets: Vec<PathBuf>,
        folder: PathBuf,
    },
    Folder(PathBuf),
}

impl Ask {
    /// What an extension's callback is given: the files, or the folder for a background item,
    /// the way nautilus-python passes them.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn targets(&self) -> &[PathBuf] {
        match self {
            Ask::Files { targets, .. } => targets,
            Ask::Folder(folder) => std::slice::from_ref(folder),
        }
    }

    /// The selected files, which Scripts get as arguments. A folder menu has no selection.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn selected(&self) -> &[PathBuf] {
        match self {
            Ask::Files { targets, .. } => targets,
            Ask::Folder(_) => &[],
        }
    }

    /// The folder the menu is over: a Script's working directory and current URI.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn folder(&self) -> &Path {
        match self {
            Ask::Files { folder, .. } | Ask::Folder(folder) => folder.as_path(),
        }
    }

    /// The extension items this menu would offer and the Scripts beside them. They stay apart
    /// so a later Scripts scan can replace its own half without asking the host again. A host
    /// failure comes back with the Scripts, so one broken extension does not hide them.
    pub(super) fn run(
        &self,
        host: &Host,
        scripts_dir: Option<&Path>,
        generation: u64,
        cancel: &AtomicBool,
    ) -> Answer {
        let scripts_at = scripts::snapshot_stamp();
        let scripts = scripts_dir.map(scripts::discover).unwrap_or_default();
        let result = match self {
            Ask::Files { targets, .. } => host.files_at(targets, generation, Some(cancel)),
            Ask::Folder(folder) => host.background_at(folder, generation, Some(cancel)),
        };
        Answer::new(self.clone(), result, scripts, scripts_at, generation)
    }
}

/// A list column an extension adds, fed by an attribute its InfoProvider sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub label: String,
    pub attribute: String,
}
