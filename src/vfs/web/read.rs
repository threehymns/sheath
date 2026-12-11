//! The read side of the browser build's filesystem.
//!
//! Everything here answers from the tree. A shared folder or a mirrored repository that has not
//! been listed yet starts the browser request and reads empty; the next frame reads it again.

use super::grant::{grant_for, request_file as request_grant_file, request_listing};
use super::meta::{DirEntry, Metadata, ReadDir};
use super::repo::{repo_for, request_file as request_repo_file, request_repo};
use super::{missing, normalize, with};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

/// Drops the cached listing of a shared folder and everything below it, so the next read asks
/// the browser again. The folder's own row stays; its children go until the fresh listing
/// lands. For a mirrored repository it clears the folder's listed/pending marks instead, so
/// an explicit Refresh retries a tree fetch that failed earlier (the rows stay until the
/// retry lands). Paths in neither have no cached listing to drop.
pub fn invalidate(path: &Path) {
    let path = normalize(path);
    let granted = grant_for(&path).is_some();
    let repo_dir = repo_for(&path).map(|(dir, ..)| PathBuf::from(dir));
    if !granted && repo_dir.is_none() {
        return;
    }
    with(|tree| {
        if granted {
            tree.listed
                .retain(|listed| listed != &path && !listed.starts_with(&path));
            tree.items
                .retain(|item| item.path == path || !item.path.starts_with(&path));
        }
        if let Some(dir) = repo_dir {
            tree.repo.listed.remove(&dir);
            tree.repo.pending.remove(&dir);
        }
    });
}

pub fn read_dir(path: &Path) -> io::Result<ReadDir> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        let listed = with(|tree| tree.listed.contains(&path));
        if !listed {
            request_listing(path.clone(), id, rel);
            return Ok(ReadDir {
                items: Vec::new(),
                at: 0,
            });
        }
        let items = with(|tree| {
            tree.children(&path)
                .into_iter()
                .map(|item| DirEntry {
                    path: item.path.clone(),
                })
                .collect()
        });
        return Ok(ReadDir { items, at: 0 });
    }
    // Each mirrored Projects folder lists itself from its repository the first time it is opened.
    if let Some((dir, repo, branch, _)) = repo_for(&path)
        && !with(|tree| tree.repo.listed.contains(Path::new(dir)))
    {
        if !with(|tree| tree.repo.pending.contains(Path::new(dir))) {
            request_repo(dir, repo, branch);
        }
        return Ok(ReadDir {
            items: Vec::new(),
            at: 0,
        });
    }
    with(|tree| {
        if !tree.find(&path).is_some_and(|item| item.is_dir) {
            return Err(if tree.find(&path).is_some() {
                io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{}: not a folder", path.display()),
                )
            } else {
                missing(&path)
            });
        }
        let items = tree
            .children(&path)
            .into_iter()
            .map(|item| DirEntry {
                path: item.path.clone(),
            })
            .collect();
        Ok(ReadDir { items, at: 0 })
    })
}

/// The folders in `dirs` the browser has not listed yet, in the order given.
fn unlisted_dirs(dirs: &[PathBuf], listed: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    dirs.iter()
        .filter(|dir| !listed.contains(dir.as_path()))
        .cloned()
        .collect()
}

/// Asks the browser to list every folder at or below `path` that it has not listed yet and
/// reports `WouldBlock` while any is missing, so a caller that is about to act on the whole
/// subtree (copy it, or copy-then-remove it) runs only on a tree whose shape is fully known.
/// Browsing keeps `read_dir`'s empty-while-pending answer instead, so no folder opening flashes
/// an error; this gate is for the mutations that would otherwise read an unlisted folder as an
/// empty one.
pub fn require_listed_subtree(path: &Path) -> io::Result<()> {
    let (dirs, listed) = with(|tree| {
        let mut dirs: Vec<PathBuf> = tree
            .items
            .iter()
            .filter(|item| item.is_dir && (item.path == path || item.path.starts_with(path)))
            .map(|item| item.path.clone())
            .collect();
        // Only granted folders have a browser listing to wait for: the demo tree is
        // complete in memory and repo mirrors track their own listed set, so gating
        // those here would WouldBlock a demo/repo copy forever.
        dirs.retain(|dir| grant_for(dir).is_some());
        dirs.sort_by(|a, b| {
            a.components()
                .count()
                .cmp(&b.components().count())
                .then_with(|| a.cmp(b))
        });
        (dirs, tree.listed.clone())
    });
    let unlisted = unlisted_dirs(&dirs, &listed);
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

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let path = normalize(path);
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
                if !rel.is_empty() {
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
    fn unlisted_dirs_are_the_ones_missing_from_the_listed_set() {
        let dirs = vec![
            PathBuf::from("/granted/a"),
            PathBuf::from("/granted/a/b"),
            PathBuf::from("/granted/a/c"),
        ];
        let listed: BTreeSet<PathBuf> = [PathBuf::from("/granted/a")].into_iter().collect();
        assert_eq!(
            unlisted_dirs(&dirs, &listed),
            vec![PathBuf::from("/granted/a/b"), PathBuf::from("/granted/a/c")],
            "only the unlisted folders gate a subtree copy, in tree order"
        );
        let all: BTreeSet<PathBuf> = dirs.iter().cloned().collect();
        assert!(unlisted_dirs(&dirs, &all).is_empty());
        assert!(unlisted_dirs(&[], &all).is_empty());
    }
}
