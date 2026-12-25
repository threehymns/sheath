use super::super::super::browser::EntryInfo;
use super::super::{Item, Tree, at, direct_child, ensure_dir, seed};
use super::assert_indexes;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// One row of the simple reference model: the same fields the tree keeps, with no index.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ModelRow {
    path: PathBuf,
    is_dir: bool,
    len: u64,
    content: Vec<u8>,
    modified: SystemTime,
    readonly: bool,
    fetched: bool,
}

impl ModelRow {
    fn from_item(item: &Item) -> Self {
        Self {
            path: item.path.clone(),
            is_dir: item.is_dir,
            len: item.len,
            content: item.content.clone(),
            modified: item.modified,
            readonly: item.readonly,
            fetched: item.fetched,
        }
    }
}

/// The reference implementation the indexed tree is checked against: a plain insertion-ordered
/// row list plus the listed-path set, with every index operation written as the obvious scan.
struct Model {
    rows: Vec<ModelRow>,
    listed: BTreeSet<PathBuf>,
    clock: u64,
}

impl Model {
    fn from_tree(tree: &Tree) -> Self {
        Self {
            rows: tree.iter().map(ModelRow::from_item).collect(),
            listed: tree.listed.clone(),
            clock: tree.clock,
        }
    }

    fn stamp(&mut self) -> SystemTime {
        self.clock += 1;
        at(self.clock)
    }

    fn find(&self, path: &Path) -> Option<&ModelRow> {
        self.rows.iter().find(|row| row.path == path)
    }

    fn find_index(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|row| row.path == path)
    }

    fn insert_entry(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        content: Vec<u8>,
        fetched: bool,
    ) -> Result<(), ()> {
        if self.find(&path).is_some() {
            return Err(());
        }
        let parent = path.parent().ok_or(())?;
        if !self.find(parent).is_some_and(|row| row.is_dir) {
            return Err(());
        }
        let len = content.len() as u64;
        let modified = self.stamp();
        self.rows.push(ModelRow {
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

    fn insert(&mut self, path: PathBuf, is_dir: bool, content: Vec<u8>) -> Result<(), ()> {
        self.insert_entry(path, is_dir, content, true)
    }

    fn insert_file(&mut self, path: PathBuf, content: Vec<u8>, fetched: bool) -> Result<(), ()> {
        self.insert_entry(path, false, content, fetched)
    }

    fn put(&mut self, path: PathBuf, content: Vec<u8>) {
        let len = content.len() as u64;
        let modified = self.stamp();
        match self.find_index(&path) {
            Some(index) => {
                let row = &mut self.rows[index];
                row.content = content;
                row.len = len;
                row.modified = modified;
            }
            None => self.rows.push(ModelRow {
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

    fn land(&mut self, dir: &Path, info: EntryInfo) {
        if !self.find(dir).is_some_and(|row| row.is_dir) {
            return;
        }
        let path = dir.join(&info.name);
        let modified = info
            .modified
            .map(|millis| SystemTime::UNIX_EPOCH + Duration::from_millis(millis as u64));
        if let Some(index) = self.find_index(&path) {
            let row = &mut self.rows[index];
            let same_len = row.len == info.size;
            let modified_changed = modified.is_some_and(|when| when != row.modified);
            row.is_dir = info.dir;
            row.len = info.size;
            if let Some(modified) = modified {
                row.modified = modified;
            }
            row.readonly = false;
            if info.dir {
                row.content.clear();
                row.fetched = true;
            } else if let Some(text) = info.text {
                row.content = text.into_bytes();
                row.fetched = true;
            } else if !(same_len && row.fetched && !modified_changed) {
                row.content.clear();
                row.fetched = false;
            }
            return;
        }
        let fetched = info.dir || info.text.is_some();
        self.rows.push(ModelRow {
            path,
            is_dir: info.dir,
            len: info.size,
            content: info.text.map(String::into_bytes).unwrap_or_default(),
            modified: modified.unwrap_or(SystemTime::UNIX_EPOCH),
            readonly: false,
            fetched,
        });
    }

    fn prune_absent(&mut self, dir: &Path, seen: &[PathBuf]) {
        let seen_set: HashSet<&Path> = seen.iter().map(PathBuf::as_path).collect();
        let mut absent = HashSet::new();
        let mut turned = HashSet::new();
        let mut turned_with_descendants = HashSet::new();
        for row in self
            .rows
            .iter()
            .filter(|row| row.path.parent() == Some(dir))
        {
            if !seen_set.contains(row.path.as_path()) {
                absent.insert(row.path.clone());
            } else if !row.is_dir {
                turned.insert(row.path.clone());
                if self
                    .rows
                    .iter()
                    .any(|other| other.path != row.path && other.path.starts_with(&row.path))
                {
                    turned_with_descendants.insert(row.path.clone());
                }
            }
        }
        self.rows.retain(|row| {
            let Some(root) = direct_child(dir, &row.path) else {
                return true;
            };
            !(absent.contains(&root)
                || (turned_with_descendants.contains(&root) && row.path != root))
        });
        self.listed.retain(|path| {
            !direct_child(dir, path)
                .is_some_and(|root| absent.contains(&root) || turned.contains(&root))
        });
    }

    fn relocate(&mut self, from: &Path, to: &Path) -> Result<(), ()> {
        let Some(source) = self.find(from) else {
            return Err(());
        };
        let source_is_dir = source.is_dir;
        if let Some(target) = self.find(to) {
            if target.is_dir || source_is_dir {
                return Err(());
            }
            self.rows.retain(|row| row.path != to);
        }
        let parent = to.parent().ok_or(())?.to_path_buf();
        if !self.find(&parent).is_some_and(|row| row.is_dir) {
            return Err(());
        }
        let modified = self.stamp();
        for row in &mut self.rows {
            if row.path == from || row.path.starts_with(from) {
                let rest = row.path.strip_prefix(from).unwrap_or(Path::new(""));
                row.path = to.join(rest);
                row.modified = modified;
            }
        }
        Ok(())
    }

    fn remove_path(&mut self, path: &Path) -> bool {
        match self.find_index(path) {
            Some(index) => {
                self.rows.remove(index);
                true
            }
            None => false,
        }
    }

    fn remove_subtree(&mut self, root: &Path, include_root: bool) -> Vec<PathBuf> {
        let mut removed = Vec::new();
        self.rows.retain(|row| {
            let gone = if include_root {
                row.path == root || row.path.starts_with(root)
            } else {
                row.path != root && row.path.starts_with(root)
            };
            if gone {
                removed.push(row.path.clone());
            }
            !gone
        });
        removed
    }

    fn invalidate_folder(&mut self, path: &Path) {
        self.listed
            .retain(|listed| listed != path && !listed.starts_with(path));
        self.remove_subtree(path, false);
    }

    fn ensure_dir(&mut self, dir: &Path) {
        if self.find(dir).is_some_and(|row| row.is_dir) {
            return;
        }
        if let Some(parent) = dir.parent() {
            self.ensure_dir(parent);
        }
        if self.find(dir).is_none() {
            let modified = self.stamp();
            self.rows.push(ModelRow {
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
}

fn assert_matches_reference(tree: &Tree, model: &Model, label: &str) {
    let got: Vec<ModelRow> = tree.iter().map(ModelRow::from_item).collect();
    assert_eq!(got, model.rows, "rows in insertion order after {label}");
    assert_eq!(tree.listed, model.listed, "listed marks after {label}");
    for row in &model.rows {
        assert_eq!(
            tree.find(&row.path).map(ModelRow::from_item).as_ref(),
            Some(row),
            "find({}) after {label}",
            row.path.display()
        );
        let Some(parent) = row.path.parent() else {
            continue;
        };
        let want: Vec<PathBuf> = model
            .rows
            .iter()
            .filter(|other| other.path.parent() == Some(parent))
            .map(|other| other.path.clone())
            .collect();
        let got: Vec<PathBuf> = tree
            .children(parent)
            .into_iter()
            .map(|item| item.path.clone())
            .collect();
        assert_eq!(got, want, "children of {} after {label}", parent.display());
    }
    assert_indexes(tree);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn universe() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let dirs: Vec<PathBuf> = [
        "/granted/r",
        "/granted/r/a",
        "/granted/r/a/x",
        "/granted/r/b",
        "/granted/r/c",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    let mut paths = dirs.clone();
    for dir in [
        "/granted/r",
        "/granted/r/a",
        "/granted/r/a/x",
        "/granted/r/b",
    ] {
        for name in ["f0.txt", "f1.txt", "f2.txt"] {
            paths.push(Path::new(dir).join(name));
        }
    }
    (paths, dirs)
}

#[test]
fn randomized_tree_matches_reference_model_through_every_mutation() {
    let (paths, dirs) = universe();
    let mut tree = seed();
    let mut model = Model::from_tree(&tree);
    for dir in ["/granted/r", "/granted/r/a", "/granted/r/b"] {
        ensure_dir(&mut tree, Path::new(dir));
        model.ensure_dir(Path::new(dir));
    }
    assert_matches_reference(&tree, &model, "setup");

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let names = ["f0.txt", "f1.txt", "f2.txt", "d0", "d1", "new.txt"];
    for step in 0..3_000 {
        let label;
        match rng.below(12) {
            0 => {
                label = "mark_listed";
                let path = paths[rng.below(paths.len())].clone();
                if model.find(&path).is_some_and(|row| row.is_dir) {
                    tree.listed.insert(path.clone());
                    model.listed.insert(path);
                }
            }
            1 => {
                label = "insert";
                let path = paths[rng.below(paths.len())].clone();
                let is_dir = rng.below(2) == 0;
                let content = vec![b'x'; rng.below(4)];
                let got = tree.insert(path.clone(), is_dir, content.clone());
                let want = model.insert(path, is_dir, content);
                assert_eq!(got.is_ok(), want.is_ok(), "insert result at step {step}");
            }
            2 => {
                label = "insert_file";
                let path = paths[rng.below(paths.len())].clone();
                let content = vec![b'y'; rng.below(3)];
                let fetched = rng.below(2) == 0;
                let got = tree.insert_file(path.clone(), content.clone(), fetched);
                let want = model.insert_file(path, content, fetched);
                assert_eq!(
                    got.is_ok(),
                    want.is_ok(),
                    "insert_file result at step {step}"
                );
            }
            3 => {
                label = "put";
                let path = paths[rng.below(paths.len())].clone();
                let content = vec![b'p'; rng.below(5)];
                tree.put(path.clone(), content.clone());
                model.put(path, content);
            }
            4 => {
                label = "land";
                let parent = dirs[rng.below(dirs.len())].clone();
                let name = names[rng.below(names.len())];
                let is_dir = rng.below(3) == 0;
                let size = rng.below(4) as u64;
                let modified = (rng.below(3) != 0)
                    .then_some(1_700_000_000_000.0 + (rng.below(3) as f64) * 1000.0);
                let text = (!is_dir && rng.below(3) == 0).then(|| format!("t{}", rng.below(3)));
                let info = EntryInfo {
                    name: name.to_owned(),
                    dir: is_dir,
                    size,
                    modified,
                    text,
                };
                tree.land(&parent, info.clone());
                model.land(&parent, info);
            }
            5 => {
                label = "prune_absent";
                let parent = dirs[rng.below(dirs.len())].clone();
                let mut seen = Vec::new();
                for name in names {
                    if rng.below(2) == 0 {
                        seen.push(parent.join(name));
                    }
                }
                if rng.below(4) == 0 {
                    seen.push(parent.join("not-there"));
                }
                tree.prune_absent(&parent, &seen);
                model.prune_absent(&parent, &seen);
            }
            6 => {
                label = "relocate";
                if !model.rows.is_empty() {
                    let from = model.rows[rng.below(model.rows.len())].path.clone();
                    let to = paths[rng.below(paths.len())].clone();
                    let got = tree.relocate(&from, &to);
                    let want = model.relocate(&from, &to);
                    assert_eq!(
                        got.is_ok(),
                        want.is_ok(),
                        "relocate {} -> {} at step {step}",
                        from.display(),
                        to.display()
                    );
                }
            }
            7 => {
                label = "remove_path";
                let path = if !model.rows.is_empty() && rng.below(4) != 0 {
                    model.rows[rng.below(model.rows.len())].path.clone()
                } else {
                    paths[rng.below(paths.len())].clone()
                };
                assert_eq!(tree.remove_path(&path), model.remove_path(&path));
            }
            8 => {
                label = "remove_subtree";
                let root = paths[rng.below(paths.len())].clone();
                let include_root = rng.below(2) == 0;
                let got = tree.remove_subtree(&root, include_root);
                let want = model.remove_subtree(&root, include_root);
                assert_eq!(got, want, "remove_subtree at step {step}");
            }
            9 => {
                label = "ensure_dir";
                let path = [
                    "/granted/r/a/new/deep",
                    "/granted/r/new/deep",
                    "/granted/r/b",
                    "/granted/r/c/d",
                ][rng.below(4)];
                ensure_dir(&mut tree, Path::new(path));
                model.ensure_dir(Path::new(path));
            }
            10 => {
                label = "invalidate";
                let path = paths[rng.below(paths.len())].clone();
                tree.invalidate_folder(&path);
                model.invalidate_folder(&path);
            }
            _ => {
                label = "ensure_then_mark";
                let path = dirs[rng.below(dirs.len())].clone();
                ensure_dir(&mut tree, &path);
                model.ensure_dir(&path);
                tree.listed.insert(path.clone());
                model.listed.insert(path);
            }
        }
        assert_matches_reference(&tree, &model, label);
    }
}
