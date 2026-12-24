//! The write side of the browser build's filesystem.
//!
//! A change lands in the tree first and goes out to the browser behind it, so a frame never waits
//! on a write. Shared folders and Sheath's own KDL files are the two places a change has to reach
//! the browser.

use super::browser;
use super::grant::{grant_for, push_to_grant};
use super::read::{invalidate, read, require_listed_subtree};
use super::state::op_done;
use super::store;
use super::{missing, normalize, with};
use std::io;
use std::path::{Path, PathBuf};

mod copy;
mod remove;

pub use copy::copy;
pub use remove::{remove_dir_all, remove_file};

/// Drops the cached listing of the folder holding `path`, so the reload a mutation ends with
/// re-asks the browser for that folder instead of answering from the tree. A path outside a
/// shared folder has nothing cached to drop.
fn invalidate_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        invalidate(parent);
    }
}

/// Drops only the parent folder's own listed mark, keeping every tree row. Making a folder
/// changes nothing in its siblings' listings, and a recursive copy is still inserting into the
/// folder it just made — and reading source rows beside it — when this runs, so the full
/// `invalidate_parent` (which drops every row below the parent, the new folder included) would
/// strand the copy it belongs to. The next listing of the parent still re-asks the browser and
/// prunes whatever the browser does not report.
fn unlist_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        with(|tree| {
            tree.listed.remove(parent);
        });
    }
}

/// Starts a browser fetch for every unfetched file at or below `from` (a mirrored
/// repository's rows carry only their size until read), then reports `WouldBlock` while
/// any was unfetched, so the caller retries once the bytes land instead of writing the
/// empty content those rows clone. No bytes are fetched for a folder itself.
fn fetch_unfetched(from: &Path) -> io::Result<()> {
    let unfetched: Vec<PathBuf> = with(|tree| {
        tree.iter()
            .filter(|item| {
                (item.path == from || item.path.starts_with(from)) && !item.is_dir && !item.fetched
            })
            .map(|item| item.path.clone())
            .collect()
    });
    if unfetched.is_empty() {
        return Ok(());
    }
    for path in &unfetched {
        match read(path) {
            Ok(_) => {
                // A demo read serves the bytes in hand without marking the row fetched,
                // so a row whose read landed is marked here; without this the recheck
                // below would WouldBlock forever on a file already read.
                with(|tree| {
                    if let Some(item) = tree.find_mut(path) {
                        item.fetched = true;
                    }
                });
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err),
        }
    }
    // Recheck the rows this call started unfetched: a read that landed (here or above)
    // leaves none behind, and only a still-pending one gates the caller.
    let still_unfetched = with(|tree| {
        unfetched.iter().any(|path| {
            tree.find(path)
                .is_some_and(|item| !item.is_dir && !item.fetched)
        })
    });
    if still_unfetched {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "the browser is still reading that file",
        ));
    }
    Ok(())
}

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let path = normalize(path.as_ref());
    let contents = contents.as_ref().to_vec();
    if let Some((id, rel)) = grant_for(&path) {
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            ));
        }
        with(|tree| {
            if tree.find(&path).is_some_and(|item| item.is_dir) {
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    format!("{}: is a folder", path.display()),
                ));
            }
            if tree.find_mut(&path).is_some() {
                let modified = tree.stamp();
                let len = contents.len() as u64;
                if let Some(item) = tree.find_mut(&path) {
                    item.content = contents.clone();
                    item.len = len;
                    item.modified = modified;
                    item.fetched = true;
                }
                return Ok(());
            }
            tree.insert(path.clone(), false, contents.clone())
        })?;
        browser::write(id, &rel, &contents, op_done);
        invalidate_parent(&path);
        return Ok(());
    }
    with(|tree| {
        if tree.find(&path).is_some_and(|item| item.is_dir) {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            ));
        }
        if tree.find_mut(&path).is_some() {
            let modified = tree.stamp();
            let len = contents.len() as u64;
            if let Some(item) = tree.find_mut(&path) {
                item.content = contents;
                item.len = len;
                item.modified = modified;
                item.fetched = true;
            }
            return Ok(());
        }
        tree.insert(path.clone(), false, contents)
    })?;
    let saved = with(|tree| tree.find(&path).map(|item| item.content.clone()));
    if let Some(saved) = saved {
        store::persist(&path, &saved);
    }
    Ok(())
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        with(|tree| tree.insert(path.clone(), true, Vec::new()))?;
        browser::create_dir(id, &rel, op_done);
        unlist_parent(&path);
        return Ok(());
    }
    with(|tree| tree.insert(path, true, Vec::new()))
}

pub fn create_dir_all(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    // A missing component inside a shared folder is created in the browser as well as in the
    // tree, exactly as `create_dir` does for one folder: a tree-only entry would vanish the
    // next time the folder is listed and pruned.
    let mut granted: Vec<(u32, String)> = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let mut created_in_grant = false;
    with(|tree| {
        let mut built = PathBuf::from("/");
        for part in path.components() {
            let std::path::Component::Normal(part) = part else {
                continue;
            };
            built.push(part);
            match tree.find(&built) {
                Some(item) if !item.is_dir => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        format!("{}: not a folder", built.display()),
                    ));
                }
                Some(_) => {}
                None => {
                    tree.insert(built.clone(), true, Vec::new())?;
                    if let Some((id, rel)) = grant_for(&built) {
                        granted.push((id, rel));
                        created.push(built.clone());
                        created_in_grant = true;
                    }
                }
            }
        }
        Ok(())
    })?;
    for (id, rel) in granted {
        browser::create_dir(id, &rel, op_done);
    }
    if created_in_grant {
        for created_path in &created {
            unlist_parent(created_path);
        }
    }
    Ok(())
}

pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let path = normalize(path);
    with(|tree| {
        if tree.find(&path).is_some() {
            Ok(path.clone())
        } else {
            Err(missing(&path))
        }
    })
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let from = normalize(from.as_ref());
    let to = normalize(to.as_ref());
    match (grant_for(&from), grant_for(&to)) {
        (Some((id, from_rel)), Some((to_id, to_rel))) => {
            if id != to_id {
                let is_dir = with(|tree| {
                    tree.find(&from)
                        .map(|item| item.is_dir)
                        .ok_or_else(|| missing(&from))
                })?;
                if is_dir {
                    // `rename_or_copy` copies such a folder child by child and then
                    // removes it — files cross through here (`read` → `browser::write`),
                    // subfolders through `create_dir` — so `CrossesDevices` is the kind
                    // it falls back on, exactly as for a file. The gate first: the
                    // fallback lists the source through `read_dir`, which answers empty
                    // for a folder the browser has not listed yet, and crossing on that
                    // would copy an empty folder and delete a full one.
                    require_listed_subtree(&from)?;
                    return Err(io::Error::new(
                        io::ErrorKind::CrossesDevices,
                        "a shared folder moves by a copy followed by a removal",
                    ));
                }
                // Files cross between shared folders as a copy followed by a removal:
                // `CrossesDevices` is the kind `rename_or_copy` falls back on, and the
                // copy reads the bytes here (`read` → `browser::write`).
                return Err(io::Error::new(
                    io::ErrorKind::CrossesDevices,
                    "a shared folder can only move items inside itself",
                ));
            }
            with(|tree| tree.relocate(&from, &to))?;
            browser::move_entry(id, &from_rel, &to_rel, op_done);
            invalidate_parent(&from);
            invalidate_parent(&to);
            Ok(())
        }
        (Some((id, from_rel)), None) => {
            let is_dir = with(|tree| {
                tree.find(&from)
                    .map(|item| item.is_dir)
                    .ok_or_else(|| missing(&from))
            })?;
            if is_dir {
                // The demo tree has no browser move either: the same copy-then-remove
                // fallback as a cross-grant move carries it, behind the same listing
                // gate so the copy is never of a folder whose shape is still unknown.
                require_listed_subtree(&from)?;
                return Err(io::Error::new(
                    io::ErrorKind::CrossesDevices,
                    "a shared folder moves by a copy followed by a removal",
                ));
            }
            let content = read(&from)?;
            with(|tree| -> io::Result<()> {
                tree.relocate(&from, &to)?;
                if let Some(item) = tree.find_mut(&to) {
                    item.len = content.len() as u64;
                    item.content = content.clone();
                    item.fetched = true;
                }
                Ok(())
            })?;
            browser::remove_entry(id, &from_rel, false, op_done);
            invalidate_parent(&from);
            Ok(())
        }
        (None, Some(_)) => {
            // The same listing gate as a cross-device folder move: an unlisted mirrored
            // folder would push only its seeded shell into the shared folder.
            require_listed_subtree(&from)?;
            // An unfetched file below `from` has no bytes to push yet; fetch it and
            // surface `WouldBlock` (the caller retries) rather than pushing an empty file.
            fetch_unfetched(&from)?;
            let ops = with(|tree| push_to_grant(tree, &from, &to))?;
            with(|tree| tree.relocate(&from, &to))?;
            for (id, rel, is_dir, content) in ops {
                if is_dir {
                    browser::create_dir(id, &rel, op_done);
                } else {
                    browser::write(id, &rel, &content, op_done);
                }
            }
            // A persisted demo file that moved into a shared folder must not resurrect
            // in the demo tree from OPFS on the next visit.
            store::forget(&from);
            invalidate_parent(&to);
            Ok(())
        }
        (None, None) => {
            // A move relocates the whole subtree: gate an unlisted mirrored folder the
            // way a copy is gated, and fetch a mirrored file's bytes before relocating
            // its row, as the move into a shared folder does above.
            require_listed_subtree(&from)?;
            fetch_unfetched(&from)?;
            let saved = with(|tree| -> io::Result<Option<Vec<u8>>> {
                tree.relocate(&from, &to)?;
                Ok(tree.find(&to).map(|item| item.content.clone()))
            })?;
            // `config::write_atomic` writes a temporary file and renames it into place, so the
            // saved copy is always the destination of a rename. The source's saved copy goes
            // first (a no-op for the atomic temp, whose name OPFS never keeps), so a rename
            // between two persisted names — or onto the source's own name — ends with the
            // destination's bytes saved and no copy left to resurrect the source.
            store::forget(&from);
            if let Some(content) = saved {
                store::persist(&to, &content);
            }
            Ok(())
        }
    }
}
