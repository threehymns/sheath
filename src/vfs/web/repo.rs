//! The demo's Projects folder, mirrored from GitHub.
//!
//! Each repository's tree is fetched the first time its folder is opened, and a file's bytes are
//! fetched when the app reads it. A tree that failed is not marked listed, so the destructive
//! listing gate keeps blocking it; it is marked failed so listing reads do not retry it in a
//! loop, and an explicit Refresh clears the mark and retries.

use super::browser;
use super::state;
use super::tree::{Item, ensure_dir};
use super::{PROJECTS, with};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Requests {
    next: u64,
    live: BTreeMap<PathBuf, u64>,
}

thread_local! {
    /// The live request token for each mirrored path whose browser fetch is in flight, so a
    /// callback from a superseded or removed request lands nowhere.
    static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
}

fn begin_request(path: &Path) -> u64 {
    REQUESTS.with(|requests| {
        let mut requests = requests.borrow_mut();
        requests.next += 1;
        let token = requests.next;
        requests.live.insert(path.to_path_buf(), token);
        token
    })
}

/// Whether `token` is still the live request for `path`, clearing it when it is.
fn finish_request(path: &Path, token: u64) -> bool {
    REQUESTS.with(|requests| {
        let mut requests = requests.borrow_mut();
        if requests.live.get(path) == Some(&token) {
            requests.live.remove(path);
            true
        } else {
            false
        }
    })
}

/// Drops the in-flight request for `path` and everything below it, so callbacks for removed
/// or invalidated paths land nowhere.
pub(super) fn cancel_pending(path: &Path) {
    REQUESTS.with(|requests| {
        requests
            .borrow_mut()
            .live
            .retain(|pending, _| pending != path && !pending.starts_with(path));
    });
}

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
/// the seeded folder as it was, shows once, and marks the root failed (see `Repo::failed`) so
/// listing reads do not retry it in a loop — explicit Refresh clears the mark and retries.
pub(super) fn request_repo(dir: &'static str, repo: &'static str, branch: &'static str) {
    let root = PathBuf::from(dir);
    let Some((root_modified, request_stamp, before)) = with(|tree| {
        let modified = tree.find(&root)?.modified;
        if !tree.repo.pending.insert(root.clone()) {
            return None;
        }
        let before: Vec<(PathBuf, bool)> = tree
            .items
            .iter()
            .filter(|item| item.path != root && item.path.starts_with(&root))
            .map(|item| (item.path.clone(), item.is_dir))
            .collect();
        Some((modified, tree.stamp(), before))
    }) else {
        return;
    };
    let token = begin_request(&root);
    let listed = root.clone();
    browser::tree(repo, branch, move |result| {
        if !finish_request(&listed, token) {
            return;
        }
        let outcome = match result {
            Ok(entries) => {
                let landed = with(|tree| {
                    tree.repo.pending.remove(&listed);
                    if !tree
                        .find(&listed)
                        .is_some_and(|item| item.is_dir && item.modified == root_modified)
                    {
                        return false;
                    }
                    // Keep rows edited locally while the fetch was in flight, plus the
                    // directories that hold them; remote entries for those paths do not
                    // overwrite them.
                    let local_rows: Vec<(PathBuf, bool)> = tree
                        .items
                        .iter()
                        .filter(|item| {
                            item.path != listed
                                && item.path.starts_with(&listed)
                                && item.modified > request_stamp
                        })
                        .map(|item| (item.path.clone(), item.is_dir))
                        .collect();
                    let local_files: Vec<PathBuf> = local_rows
                        .iter()
                        .filter(|(_, is_dir)| !*is_dir)
                        .map(|(path, _)| path.clone())
                        .collect();
                    let mut local: Vec<PathBuf> =
                        local_rows.iter().map(|(path, _)| path.clone()).collect();
                    for (path, _) in &local_rows {
                        let mut current = path.parent();
                        while let Some(parent) = current {
                            if parent == listed || !parent.starts_with(&listed) {
                                break;
                            }
                            local.push(parent.to_path_buf());
                            current = parent.parent();
                        }
                    }
                    local.sort();
                    local.dedup();
                    // Paths removed while the fetch was in flight stay removed.
                    let deleted: Vec<PathBuf> = before
                        .iter()
                        .filter(|(path, _)| tree.find(path).is_none())
                        .map(|(path, _)| path.clone())
                        .collect();
                    let deleted_dirs: Vec<PathBuf> = before
                        .iter()
                        .filter(|(path, is_dir)| *is_dir && tree.find(path).is_none())
                        .map(|(path, _)| path.clone())
                        .collect();
                    tree.items.retain(|item| {
                        (item.path != listed && !item.path.starts_with(&listed))
                            || local.contains(&item.path)
                    });
                    let modified = tree.stamp();
                    tree.items.push(Item {
                        path: listed.clone(),
                        is_dir: true,
                        len: 0,
                        content: Vec::new(),
                        modified,
                        readonly: false,
                        fetched: true,
                    });
                    for entry in entries {
                        let path = listed.join(&entry.path);
                        if local.contains(&path)
                            || deleted.contains(&path)
                            || deleted_dirs.iter().any(|dir| path.starts_with(dir))
                            || local_files
                                .iter()
                                .any(|file| path.starts_with(file) && path != *file)
                        {
                            continue;
                        }
                        if let Some(parent) = path.parent() {
                            ensure_dir(tree, parent);
                            if !tree.find(parent).is_some_and(|item| item.is_dir) {
                                continue;
                            }
                        }
                        if entry.dir {
                            ensure_dir(tree, &path);
                            continue;
                        }
                        if tree.find(&path).is_some() {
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
                    true
                });
                landed.then_some(None)
            }
            Err(error) => {
                let still_there = with(|tree| {
                    tree.repo.pending.remove(&listed);
                    tree.find(&listed)
                        .is_some_and(|item| item.is_dir && item.modified == root_modified)
                });
                still_there.then_some(Some(error))
            }
        };
        if let Some(error) = outcome {
            // A tree that failed is NOT marked listed: the listing gate must keep blocking
            // destructive copies of its seeded shell. It is marked failed instead, so listing
            // reads do not retry it in a loop (fetch → fail → touched → reload) — only an
            // explicit Refresh (invalidate) clears the mark and retries, granted parity.
            let already_listed = with(|tree| {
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
        }
        state::touched();
    });
}

/// Asks GitHub for one file's bytes. A failed fetch leaves the file unfetched, at its real
/// size, so the next read asks again rather than answering with an empty file.
pub(super) fn request_file(path: PathBuf, repo: &'static str, branch: &'static str, rel: String) {
    let Some(modified) = with(|tree| {
        let modified = tree.find(&path)?.modified;
        tree.repo.fetching.insert(path.clone()).then_some(modified)
    }) else {
        return;
    };
    let token = begin_request(&path);
    browser::file(repo, branch, &rel, move |bytes| {
        if !finish_request(&path, token) {
            return;
        }
        let failed = bytes.is_none();
        let current = with(|tree| {
            tree.repo.fetching.remove(&path);
            let Some(item) = tree.find_mut(&path) else {
                return false;
            };
            if item.fetched || item.modified != modified {
                return false;
            }
            if let Some(bytes) = bytes {
                item.len = bytes.len() as u64;
                item.content = bytes;
                item.fetched = true;
            }
            true
        });
        if failed && current {
            state::fail(format!("couldn’t read {}", path.display()));
        }
        state::touched();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_tokens_ignore_superseded_callbacks() {
        let root = Path::new("/home/you/Projects/sheath");
        let first = begin_request(root);
        let second = begin_request(root);
        assert!(!finish_request(root, first), "a superseded token is stale");
        assert!(finish_request(root, second), "the live token is current");
        assert!(!finish_request(root, second), "a token finishes once");
    }

    #[test]
    fn cancel_pending_drops_the_subtree_only() {
        let root = Path::new("/home/you/Projects/sheath");
        let tree = begin_request(root);
        let file = begin_request(&root.join("src/main.rs"));
        let other = begin_request(Path::new("/home/you/Projects/np"));
        cancel_pending(root);
        assert!(!finish_request(root, tree));
        assert!(!finish_request(&root.join("src/main.rs"), file));
        assert!(
            finish_request(Path::new("/home/you/Projects/np"), other),
            "another repository stays live"
        );
    }
}
