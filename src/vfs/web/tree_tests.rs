use super::super::browser::EntryInfo;
use super::*;
use std::collections::HashMap;

fn tree_with_fetched_file() -> Tree {
    let mut tree = seed();
    tree.push_new(Item {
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

fn named(name: &str, dir: bool) -> EntryInfo {
    EntryInfo {
        name: name.to_owned(),
        dir,
        size: if dir { 0 } else { 1 },
        modified: Some(1_700_000_000_000.0),
        text: None,
    }
}

fn assert_indexes(tree: &Tree) {
    let mut expected = HashMap::new();
    let mut parent_links = 0usize;
    for (index, slot) in tree.items.iter().enumerate() {
        let Some(item) = slot else {
            continue;
        };
        assert_eq!(tree.by_path.get(&item.path), Some(&index));
        expected.insert(item.path.clone(), index);
        if let Some(parent) = item.path.parent() {
            let siblings = tree
                .children
                .get(parent)
                .unwrap_or_else(|| panic!("{} has a child index", parent.display()));
            assert_eq!(
                siblings.iter().filter(|&&sibling| sibling == index).count(),
                1,
                "{} is indexed once under its parent",
                item.path.display()
            );
            parent_links += 1;
        }
    }
    assert_eq!(tree.by_path.len(), expected.len());
    assert_eq!(tree.iter().count(), expected.len());
    assert_eq!(
        tree.children.values().map(Vec::len).sum::<usize>(),
        parent_links
    );
    for (parent, children) in &tree.children {
        for &index in children {
            let item = tree.items[index].as_ref().expect("child slot is live");
            assert_eq!(item.path.parent(), Some(parent.as_path()));
            assert_eq!(tree.by_path.get(&item.path), Some(&index));
        }
    }
}

fn child_names(tree: &Tree, dir: &str) -> Vec<String> {
    tree.children(Path::new(dir))
        .iter()
        .map(|item| {
            item.path
                .file_name()
                .expect("child has a name")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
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
    assert_indexes(&tree);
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
    assert_indexes(&tree);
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
    assert_indexes(&tree);
}

#[test]
fn landing_upserts_without_duplicating_children_or_indexes() {
    let mut tree = seed();
    tree.land(Path::new("/granted"), named("one.txt", false));
    tree.land(Path::new("/granted"), named("two.txt", false));
    tree.land(Path::new("/granted"), named("one.txt", false));
    assert_eq!(child_names(&tree, "/granted"), ["one.txt", "two.txt"]);
    assert_indexes(&tree);
}

#[test]
fn insert_put_and_relocate_keep_path_and_parent_indexes_consistent() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/dir"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/a.txt"), false, b"a".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/b.txt"), false, b"b".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/file.txt"), false, b"one".to_vec())
        .unwrap();
    tree.insert(PathBuf::from("/granted/other.txt"), false, b"two".to_vec())
        .unwrap();
    tree.put(PathBuf::from("/granted/put.txt"), b"put".to_vec());
    assert_eq!(
        child_names(&tree, "/granted"),
        ["dir", "file.txt", "other.txt", "put.txt"]
    );
    assert_eq!(child_names(&tree, "/granted/dir"), ["a.txt", "b.txt"]);
    assert_indexes(&tree);

    tree.relocate(Path::new("/granted/dir"), Path::new("/tmp/moved"))
        .unwrap();
    assert!(tree.find(Path::new("/granted/dir")).is_none());
    assert!(tree.find(Path::new("/granted/dir/a.txt")).is_none());
    assert_eq!(
        tree.find(Path::new("/tmp/moved/a.txt")).unwrap().content,
        b"a"
    );
    assert_eq!(child_names(&tree, "/tmp/moved"), ["a.txt", "b.txt"]);
    assert!(!child_names(&tree, "/granted").contains(&"dir".to_owned()));
    assert!(child_names(&tree, "/tmp").contains(&"moved".to_owned()));
    assert_indexes(&tree);

    tree.relocate(
        Path::new("/granted/file.txt"),
        Path::new("/granted/other.txt"),
    )
    .unwrap();
    assert!(tree.find(Path::new("/granted/file.txt")).is_none());
    assert_eq!(
        tree.find(Path::new("/granted/other.txt")).unwrap().content,
        b"one"
    );
    assert_eq!(
        child_names(&tree, "/granted"),
        ["other.txt", "put.txt"],
        "replacing a file keeps one indexed row and the source slot's order"
    );
    assert_indexes(&tree);
}

#[test]
fn prune_removes_absent_subtrees_and_descendants_of_turned_files() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/dir"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/dir/keep"), true, Vec::new())
        .unwrap();
    tree.insert(
        PathBuf::from("/granted/dir/keep/deep.txt"),
        false,
        Vec::new(),
    )
    .unwrap();
    tree.insert(PathBuf::from("/granted/dir/drop"), true, Vec::new())
        .unwrap();
    tree.insert(
        PathBuf::from("/granted/dir/drop/deep.txt"),
        false,
        Vec::new(),
    )
    .unwrap();
    tree.push_new(Item {
        path: PathBuf::from("/granted/dir/turn"),
        is_dir: false,
        len: 0,
        content: Vec::new(),
        modified: at(BASE),
        readonly: false,
        fetched: true,
    });
    tree.push_new(Item {
        path: PathBuf::from("/granted/dir/turn/stale.txt"),
        is_dir: false,
        len: 0,
        content: Vec::new(),
        modified: at(BASE),
        readonly: false,
        fetched: true,
    });
    tree.listed.insert(PathBuf::from("/granted/dir"));
    tree.listed.insert(PathBuf::from("/granted/dir/drop"));
    tree.listed.insert(PathBuf::from("/granted/dir/keep"));
    assert_indexes(&tree);

    let seen = vec![
        PathBuf::from("/granted/dir/keep"),
        PathBuf::from("/granted/dir/turn"),
    ];
    tree.prune_absent(Path::new("/granted/dir"), &seen);
    assert!(tree.find(Path::new("/granted/dir/keep/deep.txt")).is_some());
    assert!(tree.find(Path::new("/granted/dir/drop")).is_none());
    assert!(tree.find(Path::new("/granted/dir/drop/deep.txt")).is_none());
    assert!(tree.find(Path::new("/granted/dir/turn")).is_some());
    assert!(
        tree.find(Path::new("/granted/dir/turn/stale.txt"))
            .is_none()
    );
    assert!(tree.listed.contains(Path::new("/granted/dir/keep")));
    assert!(!tree.listed.contains(Path::new("/granted/dir/drop")));
    assert_eq!(
        child_names(&tree, "/granted/dir"),
        ["keep", "turn"],
        "pruning keeps the remaining rows in their old order"
    );
    assert_indexes(&tree);
}

#[test]
fn an_empty_listed_folder_turned_into_a_file_loses_its_listing_mark() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/turn"), true, Vec::new())
        .unwrap();
    tree.listed.insert(PathBuf::from("/granted/turn"));
    tree.land(Path::new("/granted"), named("turn", false));
    tree.prune_absent(Path::new("/granted"), &[PathBuf::from("/granted/turn")]);
    assert!(
        !tree.listed.contains(Path::new("/granted/turn")),
        "a file is not a listed shared folder"
    );
    assert_eq!(child_names(&tree, "/granted"), ["turn"]);
    assert_indexes(&tree);
}

#[test]
fn removal_and_ensure_dir_keep_indexes_consistent_at_scale() {
    let mut tree = seed();
    tree.insert(PathBuf::from("/granted/a"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/a/b"), true, Vec::new())
        .unwrap();
    tree.insert(PathBuf::from("/granted/a/b/c.txt"), false, Vec::new())
        .unwrap();
    tree.remove_subtree(Path::new("/granted/a"), false);
    assert!(tree.find(Path::new("/granted/a")).is_some());
    assert!(tree.find(Path::new("/granted/a/b")).is_none());
    assert!(tree.find(Path::new("/granted/a/b/c.txt")).is_none());
    assert!(tree.children(Path::new("/granted/a")).is_empty());
    assert_indexes(&tree);
    tree.remove_subtree(Path::new("/granted/a"), true);
    assert!(tree.find(Path::new("/granted/a")).is_none());

    // Repeated one-file create/delete churn must not retain an unbounded hole list.
    for i in 0..200 {
        let path = PathBuf::from(format!("/granted/churn-{i}.txt"));
        tree.insert(path.clone(), false, Vec::new()).unwrap();
        assert!(tree.remove_path(&path));
    }
    assert!(
        tree.items.len() <= tree.by_path.len().saturating_mul(2) + 64,
        "holes are compacted instead of growing forever"
    );
    assert_indexes(&tree);

    ensure_dir(
        &mut tree,
        Path::new("/home/you/Projects/sheath/src/new/deep"),
    );
    assert!(
        tree.find(Path::new("/home/you/Projects/sheath/src/new/deep"))
            .is_some()
    );
    assert_eq!(
        child_names(&tree, "/home/you/Projects/sheath/src/new"),
        ["deep"]
    );
    let mut dir = PathBuf::from("/granted/bulk");
    tree.insert(dir.clone(), true, Vec::new()).unwrap();
    for i in 0..20_000 {
        dir.push(format!("file{i:05}.txt"));
        tree.insert(dir.clone(), false, Vec::new()).unwrap();
        dir.pop();
    }
    assert_eq!(tree.children(Path::new("/granted/bulk")).len(), 20_000);
    assert_indexes(&tree);
    tree.remove_subtree(Path::new("/granted/bulk"), true);
    assert!(tree.find(Path::new("/granted/bulk")).is_none());
    assert!(
        tree.find(Path::new("/granted/bulk/file19999.txt"))
            .is_none()
    );
    assert_indexes(&tree);
}

fn assert_matches_model(tree: &Tree, model: &[(PathBuf, bool)]) {
    let mut got: Vec<(PathBuf, bool)> = tree
        .iter()
        .map(|item| (item.path.clone(), item.is_dir))
        .collect();
    let mut want = model.to_vec();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, want, "every live row matches the reference model");
    let parents: std::collections::BTreeSet<PathBuf> = want
        .iter()
        .filter_map(|(path, _)| path.parent().map(Path::to_path_buf))
        .collect();
    for parent in parents {
        let mut got_children: Vec<PathBuf> = tree
            .children(&parent)
            .iter()
            .map(|item| item.path.clone())
            .collect();
        let mut want_children: Vec<PathBuf> = want
            .iter()
            .filter(|(path, _)| path.parent() == Some(parent.as_path()))
            .map(|(path, _)| path.clone())
            .collect();
        got_children.sort();
        want_children.sort();
        assert_eq!(
            got_children,
            want_children,
            "children of {} match the reference model",
            parent.display()
        );
    }
    assert_indexes(tree);
}

#[test]
fn indexed_tree_matches_a_reference_model_through_mixed_mutations() {
    let mut tree = seed();
    let mut model: Vec<(PathBuf, bool)> = tree
        .iter()
        .map(|item| (item.path.clone(), item.is_dir))
        .collect();
    assert_matches_model(&tree, &model);

    let granted = Path::new("/granted");
    let base = granted.join("model");
    tree.insert(base.clone(), true, Vec::new()).unwrap();
    model.push((base.clone(), true));
    for name in ["d0", "d1"] {
        let path = granted.join(name);
        tree.insert(path.clone(), true, Vec::new()).unwrap();
        model.push((path, true));
    }
    for i in 0..4 {
        let path = granted.join(format!("f{i}.txt"));
        tree.insert(path.clone(), false, b"x".to_vec()).unwrap();
        model.push((path, false));
    }
    assert_matches_model(&tree, &model);

    tree.land(granted, named("d2", true));
    model.push((granted.join("d2"), true));
    for i in 4..6 {
        tree.land(base.as_path(), named(&format!("f{i}.txt"), false));
        model.push((base.join(format!("f{i}.txt")), false));
    }
    assert_matches_model(&tree, &model);

    let moved = PathBuf::from("/tmp/moved");
    tree.relocate(&granted.join("d0"), &moved).unwrap();
    for (path, _) in &mut model {
        if *path == granted.join("d0") {
            *path = moved.clone();
        }
    }
    tree.insert(moved.join("a.txt"), false, b"a".to_vec())
        .unwrap();
    tree.insert(moved.join("b.txt"), false, b"b".to_vec())
        .unwrap();
    model.push((moved.join("a.txt"), false));
    model.push((moved.join("b.txt"), false));
    assert_matches_model(&tree, &model);

    tree.relocate(&moved.join("a.txt"), &moved.join("b.txt"))
        .unwrap();
    model.retain(|(path, _)| *path != moved.join("b.txt"));
    for (path, _) in &mut model {
        if *path == moved.join("a.txt") {
            *path = moved.join("b.txt");
        }
    }
    assert_matches_model(&tree, &model);

    tree.remove_subtree(&moved, false);
    model.retain(|(path, _)| *path == moved || !path.starts_with(&moved));
    assert!(tree.remove_path(&granted.join("f1.txt")));
    model.retain(|(path, _)| *path != granted.join("f1.txt"));
    let seen: Vec<PathBuf> = [
        granted.join("d1"),
        granted.join("d2"),
        base.clone(),
        granted.join("f0.txt"),
        granted.join("f2.txt"),
        granted.join("f3.txt"),
    ]
    .to_vec();
    tree.prune_absent(granted, &seen);
    model.retain(|(path, _)| path.parent() != Some(granted) || seen.contains(path));
    assert_matches_model(&tree, &model);
}

#[path = "tree_tests_model.rs"]
mod model;

#[path = "tree_tests_perf.rs"]
mod perf;
