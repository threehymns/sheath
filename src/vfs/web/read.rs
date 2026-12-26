//! The read side of the browser build's filesystem.
//!
//! Everything here answers from the tree. A shared folder or a mirrored repository that has not
//! been listed yet starts the browser request and reads empty; the next frame reads it again.

use super::grant::{grant_for, request_file as request_grant_file, request_listing};
use super::meta::{DirEntry, Metadata, ReadDir};
use super::repo::{
    cancel_pending as cancel_repo_pending, repo_for, request_file as request_repo_file,
    request_repo,
};
use super::state;
use super::store;
use super::tree::Tree;
use super::{missing, normalize, with};
use std::io;
use std::path::{Path, PathBuf};

/// Drops the cached listing of a shared folder and everything below it, so the next read asks
/// the browser again. The folder's own row stays; its children go until the fresh listing
/// lands, and any request in flight for the folder or below is cancelled so its stale answer
/// cannot land. For a mirrored repository it clears the folder's listed/pending/failed marks
/// and cancels in-flight fetches instead, so an explicit Refresh retries a tree fetch that
/// failed earlier (the rows stay until the retry lands). Paths in neither have no cached
/// listing to drop.
pub fn invalidate(path: &Path) {
    let path = normalize(path);
    let grant = grant_for(&path);
    let repo_dir = repo_for(&path).map(|(dir, ..)| PathBuf::from(dir));
    if grant.is_none() && repo_dir.is_none() {
        return;
    }
    with(|tree| {
        if grant.is_some() {
            tree.listed
                .retain(|listed| listed != &path && !listed.starts_with(&path));
            let stale: Vec<PathBuf> = tree
                .items
                .iter()
                .filter(|item| item.path == path || item.path.starts_with(&path))
                .map(|item| item.path.clone())
                .collect();
            tree.items
                .retain(|item| item.path == path || !item.path.starts_with(&path));
            for stale_path in stale {
                let _ = tree.pending.remove(&stale_path);
            }
        }
        if let Some(dir) = &repo_dir {
            tree.repo.listed.remove(dir);
            tree.repo.pending.remove(dir);
            tree.repo.failed.remove(dir);
            tree.repo
                .fetching
                .retain(|fetching| fetching != dir && !fetching.starts_with(dir));
        }
    });
    if let Some((id, rel)) = &grant {
        state::cancel_grant_requests(*id, rel);
    }
    if let Some(dir) = &repo_dir {
        cancel_repo_pending(dir);
    }
}

fn require_dir(tree: &Tree, path: &Path) -> io::Result<()> {
    if tree.find(path).is_some_and(|item| item.is_dir) {
        return Ok(());
    }
    Err(if tree.find(path).is_some() {
        io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{}: not a folder", path.display()),
        )
    } else {
        missing(path)
    })
}

/// Whether `path`'s listing is still being fetched from the browser, so its empty read is a
/// placeholder rather than a completed empty folder.
pub fn listing_pending(path: &Path) -> bool {
    let path = normalize(path);
    if grant_for(&path).is_some() {
        return !with(|tree| tree.listed.contains(&path));
    }
    if let Some((dir, ..)) = repo_for(&path) {
        return !with(|tree| tree.repo.listed.contains(Path::new(dir)));
    }
    false
}

pub fn read_dir(path: &Path) -> io::Result<ReadDir> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        let listed = with(|tree| -> io::Result<bool> {
            require_dir(tree, &path)?;
            Ok(tree.listed.contains(&path))
        })?;
        if !listed {
            if !state::has_grant_request(id, &rel) {
                let _ = with(|tree| tree.pending.remove(&path));
                request_listing(path.clone(), id, rel);
            }
            return Ok(ReadDir {
                items: Vec::new(),
                at: 0,
            });
        }
        let items = with(|tree| {
            tree.children(&path)
                .into_iter()
                .map(DirEntry::from_item)
                .collect()
        });
        return Ok(ReadDir { items, at: 0 });
    }
    // Each mirrored Projects folder lists itself from its repository the first time it is opened.
    if let Some((dir, repo, branch, _)) = repo_for(&path) {
        let (listed, failed, pending) = with(|tree| -> io::Result<(bool, bool, bool)> {
            require_dir(tree, &path)?;
            Ok((
                tree.repo.listed.contains(Path::new(dir)),
                tree.repo.failed.contains(Path::new(dir)),
                tree.repo.pending.contains(Path::new(dir)),
            ))
        })?;
        if !listed && !failed {
            if !pending {
                request_repo(dir, repo, branch);
            }
            return Ok(ReadDir {
                items: Vec::new(),
                at: 0,
            });
        }
    }
    with(|tree| {
        require_dir(tree, &path)?;
        let items = tree
            .children(&path)
            .into_iter()
            .map(DirEntry::from_item)
            .collect();
        Ok(ReadDir { items, at: 0 })
    })
}

/// The folders in `gated` whose listing has not landed yet, in the order given. Each pair
/// is a folder that has a listing to wait for — a shared folder or a mirrored repository's —
/// and whether that listing has landed; demo folders are complete in memory and never gated.
fn unlisted_dirs(gated: &[(PathBuf, bool)]) -> Vec<PathBuf> {
    gated
        .iter()
        .filter(|(_, listed)| !listed)
        .map(|(dir, _)| dir.clone())
        .collect()
}

/// Asks the browser to list every folder at or below `path` that it has not listed yet and
/// reports `WouldBlock` while any is missing, so a caller that is about to act on the whole
/// subtree (copy it, or copy-then-remove it) runs only on a tree whose shape is fully known.
/// Browsing keeps `read_dir`'s empty-while-pending answer instead, so no folder opening flashes
/// an error; this gate is for the mutations that would otherwise read an unlisted folder as an
/// empty one.
pub fn require_listed_subtree(path: &Path) -> io::Result<()> {
    let gated = with(|tree| {
        // Only granted folders and mirrored repositories have a listing to wait for: the
        // demo tree is complete in memory, so gating it here would WouldBlock a demo copy
        // forever. A repository's subfolders list with its root's tree, so they count as
        // listed once the root lands in `tree.repo.listed`; until then the seeded shell
        // folder would copy as an empty one.
        let mut gated: Vec<(PathBuf, bool)> = tree
            .items
            .iter()
            .filter(|item| item.is_dir && (item.path == path || item.path.starts_with(path)))
            .filter_map(|item| {
                if grant_for(&item.path).is_some() {
                    Some((item.path.clone(), tree.listed.contains(&item.path)))
                } else {
                    let (root, ..) = repo_for(&item.path)?;
                    Some((
                        item.path.clone(),
                        tree.repo.listed.contains(Path::new(root)),
                    ))
                }
            })
            .collect();
        gated.sort_by(|a, b| {
            a.0.components()
                .count()
                .cmp(&b.0.components().count())
                .then_with(|| a.0.cmp(&b.0))
        });
        gated
    });
    let unlisted = unlisted_dirs(&gated);
    if let Some(first) = unlisted.first() {
        for dir in &unlisted {
            let _ = read_dir(dir);
        }
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!(
                "{}: the browser is still listing that folder",
                first.display()
            ),
        ));
    }
    Ok(())
}

pub fn metadata(path: &Path) -> io::Result<Metadata> {
    let path = normalize(path);
    with(|tree| {
        let item = tree.find(&path).ok_or_else(|| missing(&path))?;
        Ok(Metadata {
            is_dir: item.is_dir,
            len: item.len,
            modified: item.modified,
            readonly: item.readonly,
        })
    })
}

/// The browser tree holds no links, so a path's own metadata is `metadata` itself. This shim
/// lets the row builder the desktop search matches cached candidates through (`Entry::at`)
/// run unchanged on the web build.
pub fn symlink_metadata(path: &Path) -> io::Result<Metadata> {
    metadata(path)
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let path = normalize(path);
    if let Some(error) = store::failed(&path) {
        return Err(io::Error::other(error));
    }
    if let Some((id, rel)) = grant_for(&path) {
        let state = with(|tree| {
            tree.find(&path)
                .map(|item| (item.is_dir, item.content.clone(), item.fetched))
        });
        return match state {
            Some((true, ..)) => Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            )),
            Some((false, content, true)) => Ok(content),
            Some((false, _, false)) => {
                if !rel.is_empty() && !state::has_grant_request(id, &rel) {
                    let _ = with(|tree| tree.pending.remove(&path));
                    request_grant_file(path.clone(), id, rel);
                }
                Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "the browser is still reading that file",
                ))
            }
            None => Err(missing(&path)),
        };
    }
    // A mirrored repository carries a path and a size; its bytes arrive when a file is read.
    if let Some((_, repo, branch, rel)) = repo_for(&path) {
        let state = with(|tree| {
            tree.find(&path)
                .map(|item| (item.is_dir, item.content.clone(), item.fetched))
        });
        return match state {
            Some((true, ..)) => Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            )),
            Some((false, content, true)) => Ok(content),
            Some((false, _, false)) => {
                if !rel.is_empty() {
                    request_repo_file(path.clone(), repo, branch, rel);
                }
                Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "GitHub is still sending that file",
                ))
            }
            None => Err(missing(&path)),
        };
    }
    with(|tree| {
        let item = tree.find(&path).ok_or_else(|| missing(&path))?;
        if item.is_dir {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            ));
        }
        Ok(item.content.clone())
    })
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the file is not text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlisted_dirs_are_the_ones_whose_listing_has_not_landed() {
        // The caller pairs each gated folder with whether its listing landed: a granted
        // folder in `tree.listed`, a mirrored folder whose repo root is in
        // `tree.repo.listed`. Demo folders never reach this list.
        let gated = vec![
            (PathBuf::from("/granted/a"), true),
            (PathBuf::from("/granted/a/b"), false),
            (PathBuf::from("/home/you/Projects/sheath/src"), false),
            (PathBuf::from("/home/you/Projects/np"), true),
        ];
        assert_eq!(
            unlisted_dirs(&gated),
            vec![
                PathBuf::from("/granted/a/b"),
                PathBuf::from("/home/you/Projects/sheath/src"),
            ],
            "only the unlisted folders gate a subtree copy, in tree order"
        );
        let all_landed: Vec<(PathBuf, bool)> =
            gated.into_iter().map(|(dir, _)| (dir, true)).collect();
        assert!(unlisted_dirs(&all_landed).is_empty());
        assert!(unlisted_dirs(&[]).is_empty());
    }

    #[test]
    fn invalidate_cancels_grant_request_generations() {
        let id = 91;
        state::add_grant(PathBuf::from("/granted/test"), id);
        let folder = state::begin_grant_request(id, "folder");
        let child = state::begin_grant_request(id, "folder/child");
        let sibling = state::begin_grant_request(id, "sibling");
        invalidate(Path::new("/granted/test/folder"));
        assert!(
            !state::finish_grant_request(id, "folder", folder),
            "the invalidated folder's request is stale"
        );
        assert!(
            !state::finish_grant_request(id, "folder/child", child),
            "requests below the invalidated folder are stale"
        );
        assert!(
            state::finish_grant_request(id, "sibling", sibling),
            "a sibling request stays live"
        );
    }
}
