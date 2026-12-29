//! The demo's Projects folder, mirrored from GitHub.
//!
//! Each repository's tree is fetched the first time its folder is opened, and a file's bytes are
//! fetched when the app reads it. A tree that failed is not marked listed, so the next listing
//! retries the fetch (in-flight duplicates are suppressed by the pending set), as granted
//! listings behave.

use super::browser;
use super::state;
use super::tree::{Item, ensure_dir};
use super::{PROJECTS, with};
use std::path::{Path, PathBuf};

/// The mirrored folder a path is in: its root, repository and branch, and the path inside that
/// repository.
pub(super) fn repo_for(path: &Path) -> Option<(&'static str, &'static str, &'static str, String)> {
    PROJECTS.iter().find_map(|(root, repo, branch)| {
        let dir = Path::new(root);
        if path != dir && !path.starts_with(dir) {
            return None;
        }
        let rel = path
            .strip_prefix(dir)
            .unwrap_or(Path::new(""))
            .to_string_lossy()
            .into_owned();
        Some((*root, *repo, *branch, rel))
    })
}

/// Asks GitHub for one mirrored repository. The tree lands on the next frame; a failure leaves
/// the folder empty, shows once, and marks the root failed (see `Repo::failed`) so listing
/// reads do not retry it in a loop — explicit Refresh clears the mark and retries.
pub(super) fn request_repo(dir: &'static str, repo: &'static str, branch: &'static str) {
    let root = PathBuf::from(dir);
    let Some(token) = with(|tree| {
        if !tree.repo.pending.insert(root.clone()) {
            return None;
        }
        tree.repo.next_token += 1;
        let token = tree.repo.next_token;
        tree.repo.tokens.insert(root.clone(), token);
        Some(token)
    }) else {
        return;
    };
    let listed = root.clone();
    browser::tree(repo, branch, move |result| {
        // A callback whose token is no longer live is stale: a refresh dropped it, or a newer
        // fetch replaced it, and its rows or failure must not land over the newer state.
        if !with(|tree| tree.repo.tokens.get(&listed) == Some(&token)) {
            return;
        }
        let error = match result {
            Ok(entries) => {
                with(|tree| {
                    tree.items
                        .retain(|item| item.path != root && !item.path.starts_with(&root));
                    let modified = tree.stamp();
                    tree.items.push(Item {
                        path: root.clone(),
                        is_dir: true,
                        len: 0,
                        content: Vec::new(),
                        modified,
                        readonly: false,
                        fetched: true,
                    });
                    for entry in entries {
                        let path = root.join(&entry.path);
                        if let Some(parent) = path.parent() {
                            ensure_dir(tree, parent);
                        }
                        if entry.dir {
                            ensure_dir(tree, &path);
                            continue;
                        }
                        let modified = tree.stamp();
                        tree.items.push(Item {
                            path,
                            is_dir: false,
                            len: entry.size,
                            content: Vec::new(),
                            modified,
                            readonly: false,
                            fetched: false,
                        });
                    }
                    tree.repo.listed.insert(listed.clone());
                });
                None
            }
            Err(error) => Some(error),
        };
        // A tree that failed is NOT marked listed: the listing gate must keep blocking
        // destructive copies of its seeded shell. It is marked failed instead, so listing
        // reads do not retry it in a loop (fetch → fail → touched → reload) — only an
        // explicit Refresh (invalidate) clears the mark and retries, granted parity.
        // A late failure landing after a duplicate fetch already listed the tree (possible
        // when invalidate dropped the pending mark mid-flight) must not fail or unlist it.
        let already_listed = with(|tree| {
            tree.repo.pending.remove(&listed);
            tree.repo.tokens.remove(&listed);
            if error.is_some() && !tree.repo.listed.contains(&listed) {
                tree.repo.failed.insert(listed.clone());
            }
            tree.repo.listed.contains(&listed)
        });
        if let Some(error) = error
            && !already_listed
        {
            state::fail(error);
        }
        state::touched();
    });
}

/// Asks GitHub for one file's bytes. A failed fetch leaves the file unfetched, at its real
/// size, so the next read asks again rather than answering with an empty file.
pub(super) fn request_file(path: PathBuf, repo: &'static str, branch: &'static str, rel: String) {
    if !with(|tree| tree.repo.fetching.insert(path.clone())) {
        return;
    }
    browser::file(repo, branch, &rel, move |bytes| {
        let failed = bytes.is_none();
        with(|tree| {
            tree.repo.fetching.remove(&path);
            if let (Some(item), Some(bytes)) = (tree.find_mut(&path), bytes) {
                item.len = bytes.len() as u64;
                item.content = bytes;
                item.fetched = true;
            }
        });
        if failed {
            state::fail(format!("couldn’t read {}", path.display()));
        }
        state::touched();
    });
}
