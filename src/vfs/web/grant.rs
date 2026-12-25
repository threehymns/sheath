//! Folders the user shares with the tab.
//!
//! A shared folder is mounted under `/granted` and browsed through the File System Access API:
//! its listing and its files arrive from the browser, and a write goes back out to it. A request
//! that has not landed only marks the path pending, so a frame never blocks on it.

use super::browser::{self, Listing, Picked};
use super::state;
pub(super) use super::state::grant_for;
use super::tree::Tree;
use super::{GRANT_ROOT, with};
use std::io;
use std::path::{Path, PathBuf};

/// Whether `path` is inside a folder the user shared with this tab.
pub fn is_granted(path: &Path) -> bool {
    state::grant_for(path).is_some()
}

fn sanitized(name: &str) -> String {
    name.replace(['/', '\\'], "-")
}

pub(super) fn mount(picked: Picked) -> PathBuf {
    let base = Path::new(GRANT_ROOT).join(sanitized(&picked.name));
    let mut root = base.clone();
    let mut n = 2;
    while with(|tree| tree.find(&root).is_some()) {
        root = base.with_file_name(format!(
            "{} {n}",
            base.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Folder".to_owned())
        ));
        n += 1;
    }
    with(|tree| {
        let _ = tree.insert(root.clone(), true, Vec::new());
    });
    state::add_grant(root.clone(), picked.id);
    root
}

/// The browser writes a demo folder moving into a shared one needs: each row's shared
/// folder and path inside it, whether it is a folder, and a file's bytes.
type GrantWrites = Vec<(u32, String, bool, Vec<u8>)>;

/// Every row below `from`, in path order, with the shared path it lands at.
pub(super) fn push_to_grant(tree: &Tree, from: &Path, to: &Path) -> io::Result<GrantWrites> {
    let mut rows: Vec<(PathBuf, bool, Vec<u8>, bool)> = tree
        .items
        .iter()
        .filter(|item| item.path == from || item.path.starts_with(from))
        .map(|item| {
            (
                item.path.clone(),
                item.is_dir,
                item.content.clone(),
                item.fetched,
            )
        })
        .collect();
    rows.sort_by_key(|(path, ..)| path.components().count());
    let mut out = Vec::new();
    for (path, is_dir, content, fetched) in rows {
        // An unfetched file's cloned content is empty (a mirrored repository's row carries
        // only its size until it is read); writing it out would land an empty file in the
        // shared folder. Refuse, so the caller asks for the bytes first and retries.
        if !is_dir && !fetched {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("{}: the browser is still reading that file", path.display()),
            ));
        }
        let rest = path.strip_prefix(from).unwrap_or(Path::new(""));
        let target = to.join(rest);
        if let Some((id, rel)) = state::grant_for(&target) {
            out.push((id, rel, is_dir, content));
        }
    }
    Ok(out)
}

pub(super) fn request_listing(path: PathBuf, id: u32, rel: String) {
    let Some(token) = with(|tree| tree.begin_request(path.clone())) else {
        return;
    };
    browser::list(id, &rel, move |listing| {
        if !with(|tree| tree.finish_request(&path, token)) {
            return;
        }
        let error = match listing {
            Listing::Entries(entries) => {
                let landed = with(|tree| {
                    if !tree.find(&path).is_some_and(|item| item.is_dir) {
                        return false;
                    }
                    let seen: Vec<PathBuf> =
                        entries.iter().map(|entry| path.join(&entry.name)).collect();
                    for entry in entries {
                        tree.land(&path, entry);
                    }
                    tree.prune_absent(&path, &seen);
                    tree.listed.insert(path.clone());
                    true
                });
                if !landed {
                    return;
                }
                None
            }
            Listing::Failed(error) => Some(error),
        };
        // Only a listing that landed marks the folder listed: a failed one leaves the folder
        // unlisted, so the next read asks the browser again instead of trusting an empty
        // answer forever.
        if let Some(error) = error {
            state::fail(error);
        }
        state::touched();
    });
}

pub(super) fn request_file(path: PathBuf, id: u32, rel: String) {
    let Some(token) = with(|tree| tree.begin_request(path.clone())) else {
        return;
    };
    browser::read(id, &rel, move |bytes| {
        if !with(|tree| tree.finish_request(&path, token)) {
            return;
        }
        let failed = bytes.is_none();
        with(|tree| {
            if let Some(item) = tree.find_mut(&path)
                && let Some(bytes) = bytes
            {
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
