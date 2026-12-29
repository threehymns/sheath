//! The tree the browser build's filesystem answers from.
//!
//! The demo home is seeded here; a shared folder lands as its listing arrives, a mirrored
//! repository as its tree arrives, and Sheath's own KDL files are put in place before the window
//! opens. Items live in stable slots, with a by-path index and a parent-to-children index, so
//! finding a row and listing a folder do not scan the whole tree.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Where the demo's clock starts; every write moves it a second on, so a renamed row sorts as
/// the newest one.
const BASE: u64 = 1_793_000_000;

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

pub(super) struct Item {
    pub(super) path: PathBuf,
    pub(super) is_dir: bool,
    pub(super) len: u64,
    pub(super) content: Vec<u8>,
    pub(super) modified: SystemTime,
    pub(super) readonly: bool,
    /// Whether a shared file's bytes have been fetched from the browser.
    pub(super) fetched: bool,
}

pub(super) struct Tree {
    /// Stable slots, in insertion order; removed rows leave a hole until a bulk compaction.
    items: Vec<Option<Item>>,
    by_path: HashMap<PathBuf, usize>,
    children: HashMap<PathBuf, Vec<usize>>,
    clock: u64,
    /// Shared folders the browser has listed, so a frame never asks twice.
    pub(super) listed: BTreeSet<PathBuf>,
    /// Shared folders and files whose browser read is still in flight.
    pub(super) pending: BTreeSet<PathBuf>,
    pub(super) repo: Repo,
}

/// The repositories behind the demo's Projects folder, each fetched once when first opened.
#[derive(Default)]
pub(super) struct Repo {
    /// Folders whose tree landed, so they list and their files are fetched as they are read.
    pub(super) listed: BTreeSet<PathBuf>,
    /// Tree requests in flight, so a frame never asks twice.
    pub(super) pending: BTreeSet<PathBuf>,
    /// Roots whose fetch failed: not listed, not retried per read; Refresh clears this.
    pub(super) failed: BTreeSet<PathBuf>,
    /// Files whose bytes the browser is fetching.
    pub(super) fetching: BTreeSet<PathBuf>,
}

impl Tree {
    pub(super) fn find(&self, path: &Path) -> Option<&Item> {
        let index = *self.by_path.get(path)?;
        self.items[index].as_ref()
    }

    pub(super) fn find_mut(&mut self, path: &Path) -> Option<&mut Item> {
        let index = *self.by_path.get(path)?;
        self.items[index].as_mut()
    }

    pub(super) fn children(&self, path: &Path) -> Vec<&Item> {
        // Insertion order, unsorted: every caller sorts (display rows, search
        // results), only counts/sums, or only checks emptiness, so the old
        // by-full-path sort here was discarded work on every `read_dir`.
        self.children
            .get(path)
            .map(|indexes| {
                indexes
                    .iter()
                    .filter_map(|&index| self.items[index].as_ref())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().flatten()
    }

    pub(super) fn stamp(&mut self) -> SystemTime {
        self.clock += 1;
        at(self.clock)
    }

    /// Adds an item whose path and parent have already been checked, keeping both indexes in
    /// step. New rows always take a fresh slot, after every existing row.
    pub(super) fn push_new(&mut self, item: Item) {
        let path = item.path.clone();
        let parent = path.parent().map(Path::to_path_buf);
        let index = self.items.len();
        self.items.push(Some(item));
        self.by_path.insert(path, index);
        if let Some(parent) = parent {
            self.children.entry(parent).or_default().push(index);
        }
    }

    pub(super) fn insert(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        content: Vec<u8>,
    ) -> io::Result<()> {
        self.insert_entry(path, is_dir, content, true)
    }

    /// Adds a file from a copy, preserving whether its bytes have been fetched.
    pub(super) fn insert_file(
        &mut self,
        path: PathBuf,
        content: Vec<u8>,
        fetched: bool,
    ) -> io::Result<()> {
        self.insert_entry(path, false, content, fetched)
    }

    fn insert_entry(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        content: Vec<u8>,
        fetched: bool,
    ) -> io::Result<()> {
        if self.by_path.contains_key(&path) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{}: already exists", path.display()),
            ));
        }
        let parent = path.parent().ok_or_else(|| super::missing(&path))?;
        if !self.find(parent).is_some_and(|item| item.is_dir) {
            return Err(super::missing(parent));
        }
        let len = content.len() as u64;
        let modified = self.stamp();
        self.push_new(Item {
            path,
            is_dir,
            len,
            content,
            modified,
            readonly: false,
            fetched,
        });
        Ok(())
    }

    /// Adds a file from OPFS, replacing whatever the demo seeded at that path.
    pub(super) fn put(&mut self, path: PathBuf, content: Vec<u8>) {
        let len = content.len() as u64;
        let modified = self.stamp();
        match self.find_mut(&path) {
            Some(item) => {
                item.content = content;
                item.len = len;
                item.modified = modified;
            }
            None => self.push_new(Item {
                path,
                is_dir: false,
                len,
                content,
                modified,
                readonly: false,
                fetched: true,
            }),
        }
    }

    pub(super) fn relocate(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let Some(source) = self.find(from) else {
            return Err(super::missing(from));
        };
        let source_is_dir = source.is_dir;
        // `std::fs::rename` replaces an existing file, which is how `config::write_atomic`
        // puts a temp file in place; folders still can't land on something.
        if let Some(target) = self.find(to) {
            if target.is_dir || source_is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{}: already exists", to.display()),
                ));
            }
            self.remove_path(to);
        }
        let parent = to.parent().ok_or_else(|| super::missing(to))?.to_path_buf();
        if !self.find(&parent).is_some_and(|item| item.is_dir) {
            return Err(super::missing(&parent));
        }
        let modified = self.stamp();
        let moved: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let item = slot.as_ref()?;
                (item.path == from || item.path.starts_with(from)).then_some(index)
            })
            .collect();
        for index in moved {
            let item = self.items[index].as_mut().expect("indexed row is live");
            let rest = item.path.strip_prefix(from).unwrap_or(Path::new(""));
            item.path = to.join(rest);
            item.modified = modified;
        }
        self.rebuild_indexes();
        Ok(())
    }

    pub(super) fn land(&mut self, dir: &Path, info: super::browser::EntryInfo) {
        // A listing for a folder that has gone since it was asked for lands nowhere, rather
        // than resurrecting the folder's children under a parent that is no longer there.
        if !self.find(dir).is_some_and(|item| item.is_dir) {
            return;
        }
        let path = dir.join(&info.name);
        let modified = info
            .modified
            .map(|millis| SystemTime::UNIX_EPOCH + Duration::from_millis(millis as u64));
        // A re-listing upserts (size/time/kind may have changed); fetched bytes stay
        // when the listing carries none and neither size nor modified time changed.
        if let Some(item) = self.find_mut(&path) {
            let same_len = item.len == info.size;
            let modified_changed = modified.is_some_and(|when| when != item.modified);
            item.is_dir = info.dir;
            item.len = info.size;
            if let Some(modified) = modified {
                item.modified = modified;
            }
            item.readonly = false;
            if info.dir {
                item.content.clear();
                item.fetched = true;
            } else if let Some(text) = info.text {
                item.content = text.into_bytes();
                item.fetched = true;
            } else if !(same_len && item.fetched && !modified_changed) {
                item.content.clear();
                item.fetched = false;
            }
            return;
        }
        let fetched = info.dir || info.text.is_some();
        self.push_new(Item {
            path,
            is_dir: info.dir,
            len: info.size,
            content: info.text.map(String::into_bytes).unwrap_or_default(),
            modified: modified.unwrap_or(SystemTime::UNIX_EPOCH),
            readonly: false,
            fetched,
        });
    }

    /// Drops absent direct children (and below them) and their listings; a child now
    /// listed as a file keeps no descendants either.
    pub(super) fn prune_absent(&mut self, dir: &Path, seen: &[PathBuf]) {
        let seen_set: HashSet<&Path> = seen.iter().map(PathBuf::as_path).collect();
        let children = self.children.get(dir).cloned().unwrap_or_default();
        let mut absent = HashSet::new();
        // Every non-folder direct child loses its listing mark, even an empty folder that
        // has no descendant rows to remove. Only those with descendants need a subtree scan.
        let mut turned = HashSet::new();
        let mut turned_with_descendants = HashSet::new();
        for index in children {
            let Some(item) = self.items[index].as_ref() else {
                continue;
            };
            if !seen_set.contains(item.path.as_path()) {
                absent.insert(item.path.clone());
            } else if !item.is_dir {
                turned.insert(item.path.clone());
                if self.children.contains_key(&item.path) {
                    turned_with_descendants.insert(item.path.clone());
                }
            }
        }
        if !absent.is_empty() || !turned_with_descendants.is_empty() {
            self.remove_matching(|item| {
                let Some(root) = direct_child(dir, &item.path) else {
                    return false;
                };
                absent.contains(&root)
                    || (turned_with_descendants.contains(&root) && item.path != root)
            });
        }
        if !absent.is_empty() || !turned.is_empty() {
            let closed = |path: &Path| {
                direct_child(dir, path)
                    .is_some_and(|root| absent.contains(&root) || turned.contains(&root))
            };
            self.listed.retain(|path| !closed(path));
        }
    }

    /// Removes one row and its indexes, returning whether it was present.
    pub(super) fn remove_path(&mut self, path: &Path) -> bool {
        let Some(&index) = self.by_path.get(path) else {
            return false;
        };
        let item = self.items[index].take().expect("indexed row is live");
        let parent = item.path.parent().map(Path::to_path_buf);
        self.by_path.remove(path);
        if let Some(parent) = parent
            && let Some(siblings) = self.children.get_mut(&parent)
        {
            siblings.retain(|&sibling| sibling != index);
            if siblings.is_empty() {
                self.children.remove(&parent);
            }
        }
        if self.items.len() > self.by_path.len().saturating_mul(2) + 64 {
            self.compact();
            self.rebuild_indexes();
        }
        true
    }

    /// Drops a folder's cached listing mark and every row below it, keeping the folder itself.
    pub(super) fn invalidate_folder(&mut self, path: &Path) {
        self.listed
            .retain(|listed| listed != path && !listed.starts_with(path));
        self.remove_subtree(path, false);
    }

    /// Removes every row at or below `root`, or only rows strictly below it.
    pub(super) fn remove_subtree(&mut self, root: &Path, include_root: bool) -> Vec<PathBuf> {
        self.remove_matching(|item| {
            if include_root {
                item.path == root || item.path.starts_with(root)
            } else {
                item.path != root && item.path.starts_with(root)
            }
        })
    }

    fn remove_matching(&mut self, mut remove: impl FnMut(&Item) -> bool) -> Vec<PathBuf> {
        let mut removed = Vec::new();
        for slot in &mut self.items {
            if let Some(item) = slot
                && remove(item)
            {
                removed.push(item.path.clone());
                *slot = None;
            }
        }
        if !removed.is_empty() {
            self.compact();
            self.rebuild_indexes();
        }
        removed
    }

    /// Rebuilds both indexes from the live slots, preserving insertion order.
    pub(super) fn rebuild_indexes(&mut self) {
        let mut by_path = HashMap::new();
        let mut children: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for (index, slot) in self.items.iter().enumerate() {
            let Some(item) = slot else {
                continue;
            };
            if let Some(parent) = item.path.parent() {
                children
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(index);
            }
            by_path.insert(item.path.clone(), index);
        }
        self.by_path = by_path;
        self.children = children;
    }

    fn compact(&mut self) {
        let live = self.items.iter().flatten().count();
        if self.items.len() <= live + 64 || self.items.len() <= live.saturating_mul(2) {
            return;
        }
        let mut items = Vec::with_capacity(live);
        for item in self.items.drain(..).flatten() {
            items.push(Some(item));
        }
        self.items = items;
    }
}

/// The direct child of `dir` that contains `path`, or `None` for `dir` itself and rows
/// outside it.
fn direct_child(dir: &Path, path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(dir).ok()?;
    let first = rel.components().next()?;
    Some(dir.join(first.as_os_str()))
}

pub(super) fn seed() -> Tree {
    let mut tree = Tree {
        items: Vec::new(),
        by_path: HashMap::new(),
        children: HashMap::new(),
        clock: BASE,
        listed: BTreeSet::new(),
        pending: BTreeSet::new(),
        repo: Repo::default(),
    };
    for (path, is_dir) in [
        ("/", true),
        ("/granted", true),
        ("/home", true),
        ("/home/you", true),
        ("/home/you/Desktop", true),
        ("/home/you/Documents", true),
        ("/home/you/Downloads", true),
        ("/home/you/Pictures", true),
        ("/home/you/Projects", true),
        ("/home/you/Projects/sheath", true),
        ("/home/you/Projects/sheath/src", true),
        ("/home/you/Projects/np", true),
        ("/home/you/.config", true),
        ("/home/you/.config/sheath", true),
        ("/home/you/.local", true),
        ("/home/you/.local/state", true),
        ("/home/you/.local/state/sheath", true),
        ("/tmp", true),
    ] {
        tree.push_new(Item {
            path: PathBuf::from(path),
            is_dir,
            len: 0,
            content: Vec::new(),
            modified: at(BASE),
            readonly: false,
            fetched: true,
        });
    }
    for (path, contents) in [
        (
            "/home/you/README.md",
            "# Sheath\n\nA file manager running in a browser tab on Rune's web target.\n\n\
             This folder lives in memory: open, rename and copy what you like, then reload to\n\
             start over. Settings are kept in the browser's origin-private filesystem.\n",
        ),
        (
            "/home/you/Documents/notes.md",
            "# Notes\n\n- The web build browses this demo tree.\n- Renames and copies stay in the tab.\n- A reload puts the demo files back.\n",
        ),
        (
            "/home/you/Documents/plan.txt",
            "1. Browse the demo folder.\n2. Switch to the grid.\n3. Read a preview.\n",
        ),
        (
            "/home/you/Downloads/release-notes.txt",
            "Sheath web preview\n\nRenders through Rune's WebGPU canvas. Settings and places\n\
             live in OPFS; folders you share with the tab can be edited.\n",
        ),
        (
            "/home/you/Pictures/README.txt",
            "Share a folder from the path bar to browse pictures here.\n",
        ),
    ] {
        let len = contents.len() as u64;
        tree.push_new(Item {
            path: PathBuf::from(path),
            is_dir: false,
            len,
            content: contents.as_bytes().to_vec(),
            modified: at(BASE),
            readonly: false,
            fetched: true,
        });
    }
    debug_assert!(
        tree.iter().all(|item| item.path == Path::new("/")
            || tree
                .iter()
                .any(|parent| parent.is_dir && Some(parent.path.as_path()) == item.path.parent())),
        "every seeded item has its folder"
    );
    tree
}

/// Makes sure `dir` is in the tree, creating it and its parents.
pub(super) fn ensure_dir(tree: &mut Tree, dir: &Path) {
    if tree.find(dir).is_some_and(|item| item.is_dir) {
        return;
    }
    if let Some(parent) = dir.parent() {
        ensure_dir(tree, parent);
    }
    if tree.find(dir).is_none() {
        let modified = tree.stamp();
        tree.push_new(Item {
            path: dir.to_path_buf(),
            is_dir: true,
            len: 0,
            content: Vec::new(),
            modified,
            readonly: false,
            fetched: true,
        });
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
