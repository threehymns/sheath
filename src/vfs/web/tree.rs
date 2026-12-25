//! The tree the browser build's filesystem answers from.
//!
//! One flat list of items, found by path. The demo home is seeded here; a shared folder lands as
//! its listing arrives, a mirrored repository as its tree arrives, and Sheath's own KDL files are
//! put in place before the window opens.

use std::collections::BTreeSet;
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
    pub(super) items: Vec<Item>,
    clock: u64,
    /// Shared folders the browser has listed, so a frame never asks twice.
    pub(super) listed: BTreeSet<PathBuf>,
    /// Shared folders and files whose browser read is still in flight.
    pub(super) pending: BTreeSet<PathBuf>,
    /// Files whose last browser read failed. They are not retried on every preview frame;
    /// Refresh, a new listing, or a changed path clears the mark and tries again.
    pub(super) read_failed: BTreeSet<PathBuf>,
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
        self.items.iter().find(|item| item.path == path)
    }

    pub(super) fn find_mut(&mut self, path: &Path) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.path == path)
    }

    pub(super) fn children(&self, path: &Path) -> Vec<&Item> {
        // Insertion order, unsorted: every caller sorts (display rows, search
        // results), only counts/sums, or only checks emptiness, so the old
        // by-full-path sort here was discarded work on every `read_dir`.
        self.items
            .iter()
            .filter(|item| item.path != path && item.path.parent() == Some(path))
            .collect()
    }

    pub(super) fn stamp(&mut self) -> SystemTime {
        self.clock += 1;
        at(self.clock)
    }

    pub(super) fn insert(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        content: Vec<u8>,
    ) -> io::Result<()> {
        if self.find(&path).is_some() {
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
        self.items.push(Item {
            path,
            is_dir,
            len,
            content,
            modified,
            readonly: false,
            fetched: true,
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
            None => self.items.push(Item {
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
            self.items.retain(|item| item.path != to);
        }
        let parent = to.parent().ok_or_else(|| super::missing(to))?.to_path_buf();
        if !self.find(&parent).is_some_and(|item| item.is_dir) {
            return Err(super::missing(&parent));
        }
        let modified = self.stamp();
        for item in &mut self.items {
            if item.path == from || item.path.starts_with(from) {
                let rest = item.path.strip_prefix(from).unwrap_or(Path::new(""));
                item.path = to.join(rest);
                item.modified = modified;
            }
        }
        self.read_failed
            .retain(|path| path != from && !path.starts_with(from));
        Ok(())
    }

    pub(super) fn land(&mut self, dir: &Path, info: super::browser::EntryInfo) {
        // A listing for a folder that has gone since it was asked for lands nowhere, rather
        // than resurrecting the folder's children under a parent that is no longer there.
        if !self.find(dir).is_some_and(|item| item.is_dir) {
            return;
        }
        let path = dir.join(&info.name);
        self.read_failed.remove(&path);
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
        self.items.push(Item {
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
        let absent: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|item| item.path.parent() == Some(dir) && !seen.contains(&item.path))
            .map(|item| item.path.clone())
            .collect();
        let turned_file: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|item| {
                item.path.parent() == Some(dir) && seen.contains(&item.path) && !item.is_dir
            })
            .map(|item| item.path.clone())
            .collect();
        if absent.is_empty() && turned_file.is_empty() {
            return;
        }
        self.items.retain(|item| {
            !absent
                .iter()
                .any(|root| item.path == *root || item.path.starts_with(root))
                && !turned_file
                    .iter()
                    .any(|root| item.path != *root && item.path.starts_with(root))
        });
        let gone = |path: &PathBuf| {
            absent
                .iter()
                .chain(&turned_file)
                .any(|root| path == root || path.starts_with(root))
        };
        self.listed.retain(|path| !gone(path));
        self.read_failed.retain(|path| !gone(path));
    }
}

pub(super) fn seed() -> Tree {
    let mut tree = Tree {
        items: Vec::new(),
        clock: BASE,
        listed: BTreeSet::new(),
        pending: BTreeSet::new(),
        read_failed: BTreeSet::new(),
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
        tree.items.push(Item {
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
        tree.items.push(Item {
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
        tree.items.iter().all(|item| item.path == Path::new("/")
            || tree
                .items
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
        tree.items.push(Item {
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
mod tests {
    use super::super::browser::EntryInfo;
    use super::*;

    fn tree_with_fetched_file() -> Tree {
        let mut tree = seed();
        tree.items.push(Item {
            path: PathBuf::from("/granted/notes.txt"),
            is_dir: false,
            len: 3,
            content: b"old".to_vec(),
            modified: at(1_700_000_000),
            readonly: false,
            fetched: true,
        });
        tree
    }

    fn entry(modified_seconds: u64, text: Option<&str>) -> EntryInfo {
        EntryInfo {
            name: "notes.txt".to_owned(),
            dir: false,
            size: 3,
            modified: Some((modified_seconds * 1000) as f64),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn relisting_with_a_new_modified_time_drops_fetched_bytes() {
        let mut tree = tree_with_fetched_file();
        tree.land(Path::new("/granted"), entry(1_700_000_060, None));
        let item = tree
            .find(Path::new("/granted/notes.txt"))
            .expect("row survives");
        assert!(!item.fetched);
        assert!(item.content.is_empty());
        assert_eq!(item.modified, at(1_700_000_060));
    }

    #[test]
    fn a_read_failure_mark_clears_on_a_new_listing_and_when_the_file_goes() {
        let mut tree = tree_with_fetched_file();
        tree.read_failed.insert(PathBuf::from("/granted/notes.txt"));
        tree.land(Path::new("/granted"), entry(1_700_000_000, None));
        assert!(
            !tree.read_failed.contains(Path::new("/granted/notes.txt")),
            "a fresh listing clears an old read failure"
        );
        tree.read_failed.insert(PathBuf::from("/granted/notes.txt"));
        tree.prune_absent(Path::new("/granted"), &[]);
        assert!(
            !tree.read_failed.contains(Path::new("/granted/notes.txt")),
            "a file that vanished drops its read failure mark"
        );
    }

    #[test]
    fn relisting_with_the_same_modified_time_keeps_fetched_bytes() {
        let mut tree = tree_with_fetched_file();
        tree.land(Path::new("/granted"), entry(1_700_000_000, None));
        let item = tree
            .find(Path::new("/granted/notes.txt"))
            .expect("row survives");
        assert!(item.fetched);
        assert_eq!(item.content, b"old");
    }

    #[test]
    fn relisting_with_text_keeps_the_new_bytes_despite_a_new_modified_time() {
        let mut tree = tree_with_fetched_file();
        tree.land(Path::new("/granted"), entry(1_700_000_060, Some("new")));
        let item = tree
            .find(Path::new("/granted/notes.txt"))
            .expect("row survives");
        assert!(item.fetched);
        assert_eq!(item.content, b"new");
    }

    fn bench_item(path: PathBuf, is_dir: bool, len: u64) -> Item {
        Item {
            path,
            is_dir,
            len,
            content: Vec::new(),
            modified: at(BASE),
            readonly: false,
            fetched: true,
        }
    }

    /// Perf bench (ignored; no wasm test runner in repo — CI only
    /// compile-checks it with `cargo check --target wasm32-unknown-unknown
    /// --tests`). Times the navigation loop (`read_dir` + per-row
    /// `metadata()`, as `Entry::read` does) and a `folder_size`-style subtree
    /// walk (`file_type()` then `metadata()` per file, as `app/size.rs` does)
    /// over a fixture adding ~20_000 items to the seeded tree: one folder of
    /// k=1_000 rows (`/perfbench`) and 19 filler folders of 1_000 files under
    /// `/perffiller` (19_000 files) for the subtree walk. Prints the median
    /// of 5 reps.
    ///
    /// Deterministic operation counts this bench exists to eliminate (per
    /// navigation of the k-row folder in an N-item tree; formula first, then
    /// this fixture at N≈20_000, k=1_000):
    /// - linear `find`s from per-row `metadata()`: k → 0 (fixture: 1_000 → 0),
    ///   i.e. ~k·N/2 compares on average, ~k·N at the tree end → 0
    ///   (fixture at tree end, filler first: ~19_500_000 → 0);
    /// - `normalize` allocations from per-row `metadata()`: ≥k → 0
    ///   (fixture: ≥1_000 → 0);
    /// - discarded `children()` sort compares: ~k·log2(k) → 0 per `read_dir`
    ///   (fixture: ~10_000 → 0), paid again per subfolder in the subtree walk;
    /// - `folder_size` subtree: 2 `find`s per file (`file_type()` + `metadata()`)
    ///   → 0 (fixture subtree: 38_000 → 0 finds over 19_000 files).
    /// `children()` still scans all N items per `read_dir` (no index yet);
    /// those parent compares remain after the fix and are not counted above.
    #[test]
    #[ignore = "perf bench: wasm-only tree, no wasm test runner in repo"]
    fn perf_read_dir_metadata_and_folder_size() {
        use std::hint::black_box;
        use std::time::Instant;

        const K: usize = 1_000;
        const FILLER_DIRS: usize = 19;
        const REPS: usize = 5;

        // Filler first, so `/perfbench` rows sit at the tree end (see counts above).
        super::super::with(|tree| {
            tree.items
                .push(bench_item(PathBuf::from("/perffiller"), true, 0));
            for j in 0..FILLER_DIRS {
                tree.items.push(bench_item(
                    PathBuf::from(format!("/perffiller/sub{j:02}")),
                    true,
                    0,
                ));
                for i in 0..K {
                    tree.items.push(bench_item(
                        PathBuf::from(format!("/perffiller/sub{j:02}/file{i:04}.txt")),
                        false,
                        i as u64,
                    ));
                }
            }
            tree.items
                .push(bench_item(PathBuf::from("/perfbench"), true, 0));
            for i in 0..K {
                tree.items.push(bench_item(
                    PathBuf::from(format!("/perfbench/file{i:04}.txt")),
                    false,
                    i as u64,
                ));
            }
        });

        let median = |mut durations: Vec<std::time::Duration>| {
            durations.sort();
            durations[REPS / 2]
        };

        let navigation = || {
            let mut total_len = 0u64;
            let read =
                super::super::read::read_dir(Path::new("/perfbench")).expect("bench folder lists");
            for entry in read.flatten() {
                total_len += entry.metadata().expect("row metadata").len();
            }
            total_len
        };
        assert_eq!(navigation(), 499_500, "warmup: every bench row counted");
        let mut durations = Vec::new();
        for _ in 0..REPS {
            let started = Instant::now();
            let total_len = navigation();
            durations.push(started.elapsed());
            black_box(total_len);
        }
        println!(
            "perf web navigation read_dir+metadata median: {:?} (k={K}, reps={REPS})",
            median(durations)
        );

        let subtree = || {
            let mut bytes = 0u64;
            let mut items = 0usize;
            let mut stack = vec![PathBuf::from("/perffiller")];
            while let Some(dir) = stack.pop() {
                let read = super::super::read::read_dir(&dir).expect("filler folder lists");
                for entry in read.flatten() {
                    items += 1;
                    let file_type = entry.file_type().expect("row file type");
                    if file_type.is_dir() {
                        stack.push(entry.path());
                    } else if file_type.is_file() {
                        bytes += entry.metadata().expect("row metadata").len();
                    }
                }
            }
            (bytes, items)
        };
        assert_eq!(
            subtree(),
            (9_490_500, 19_019),
            "warmup: whole fixture walked"
        );
        let mut durations = Vec::new();
        for _ in 0..REPS {
            let started = Instant::now();
            let walked = subtree();
            durations.push(started.elapsed());
            black_box(walked);
        }
        println!(
            "perf web folder_size subtree median: {:?} (files={}, reps={REPS})",
            median(durations),
            FILLER_DIRS * K
        );
    }
}
