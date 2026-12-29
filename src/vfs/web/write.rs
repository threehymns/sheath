//! The write side of the browser build's filesystem.
//!
//! A change lands in the tree first and goes out to the browser behind it, so a frame never waits
//! on a write. Shared folders and Sheath's own KDL files are the two places a change has to reach
//! the browser.

use super::browser;
use super::grant::{grant_for, push_to_grant};
use super::read::{invalidate, read, require_listed_subtree};
use super::state::{self, op_done};
use super::store;
use super::{missing, normalize, with};
use std::io;
use std::path::{Path, PathBuf};

/// Drops the cached listing of the folder holding `path`, and every row below it, so the
/// reload a mutation ends with re-asks the browser for that folder instead of answering from
/// the tree. Any request in flight for that folder or below is cancelled too, so its stale
/// answer cannot land after the change. A path outside a shared folder has nothing cached to
/// drop.
fn invalidate_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        with(|tree| tree.cancel_pending_tree(parent));
        invalidate(parent);
    }
}

/// Drops only the parent folder's own listed mark and pending listing, keeping every tree row.
/// Making a folder changes nothing in its siblings' listings, and a recursive copy is still
/// inserting into the folder it just made — and reading source rows beside it — when this runs,
/// so the full `invalidate_parent` (which drops every row below the parent, the new folder
/// included) would strand the copy it belongs to. The next listing of the parent still re-asks
/// the browser and prunes whatever the browser does not report.
fn unlist_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        let grant = grant_for(parent);
        with(|tree| {
            tree.listed.remove(parent);
            tree.cancel_pending(parent);
        });
        if let Some((id, rel)) = grant {
            state::cancel_grant_requests(id, &rel);
        }
    }
}

/// Every path at or below `path`, captured before a move so the old locations' OPFS copies
/// can be forgotten after the move lands.
fn subtree_paths(path: &Path) -> Vec<PathBuf> {
    with(|tree| {
        tree.items
            .iter()
            .filter(|item| item.path == path || item.path.starts_with(path))
            .map(|item| item.path.clone())
            .collect()
    })
}

/// Saves every file at or below `path` whose new location OPFS keeps, so a copy or move into
/// Sheath's own folders survives the next visit.
fn persist_tree(path: &Path) {
    let files: Vec<(PathBuf, Vec<u8>)> = with(|tree| {
        tree.items
            .iter()
            .filter(|item| {
                !item.is_dir
                    && (item.path == path || item.path.starts_with(path))
                    && item.path.parent().is_some_and(|parent| {
                        parent == Path::new(super::CONFIG_DIR)
                            || parent == Path::new(super::STATE_DIR)
                    })
            })
            .map(|item| (item.path.clone(), item.content.clone()))
            .collect()
    });
    for (path, content) in files {
        store::persist(&path, &content);
    }
}

/// Starts a browser fetch for every unfetched file at or below `from` (a mirrored
/// repository's rows carry only their size until read), then reports `WouldBlock` while
/// any was unfetched, so the caller retries once the bytes land instead of writing the
/// empty content those rows clone. No bytes are fetched for a folder itself.
fn fetch_unfetched(from: &Path) -> io::Result<()> {
    let unfetched: Vec<PathBuf> = with(|tree| {
        tree.items
            .iter()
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
    let contents = contents.as_ref();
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
            if tree.find(&path).is_none() {
                let parent = path.parent().ok_or_else(|| missing(&path))?;
                if !tree.find(parent).is_some_and(|item| item.is_dir) {
                    return Err(missing(parent));
                }
            }
            Ok(())
        })?;
        browser::write(id, &rel, contents, op_done);
        invalidate_parent(&path);
        return Ok(());
    }
    let contents = contents.to_vec();
    let len = contents.len() as u64;
    let saved = contents.clone();
    with(|tree| -> io::Result<()> {
        if tree.find(&path).is_some_and(|item| item.is_dir) {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            ));
        }
        let modified = tree.stamp();
        if let Some(item) = tree.find_mut(&path) {
            item.content = contents;
            item.len = len;
            item.modified = modified;
            item.fetched = true;
            return Ok(());
        }
        tree.insert(path.clone(), false, contents)
    })?;
    store::persist(&path, &saved);
    Ok(())
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{}: already exists", path.display()),
            ));
        }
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
                        if !rel.is_empty() {
                            granted.push((id, rel));
                        }
                        created.push(built.clone());
                    }
                }
            }
        }
        Ok(())
    })?;
    for (id, rel) in granted {
        browser::create_dir(id, &rel, op_done);
    }
    for created_path in &created {
        unlist_parent(created_path);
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
    if from == to {
        return with(|tree| {
            if tree.find(&from).is_some() {
                Ok(())
            } else {
                Err(missing(&from))
            }
        });
    }
    if let Some((_, from_rel)) = grant_for(&from)
        && from_rel.is_empty()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{}: a shared folder cannot be moved", from.display()),
        ));
    }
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
            let len = content.len() as u64;
            with(|tree| -> io::Result<()> {
                tree.relocate(&from, &to)?;
                let item = tree
                    .find_mut(&to)
                    .expect("relocate leaves the item at its destination");
                item.len = len;
                item.content = content;
                item.fetched = true;
                Ok(())
            })?;
            persist_tree(&to);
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
            let moved = subtree_paths(&from);
            with(|tree| tree.relocate(&from, &to))?;
            for (id, rel, is_dir, content) in ops {
                if is_dir {
                    browser::create_dir(id, &rel, op_done);
                } else {
                    browser::write(id, &rel, &content, op_done);
                }
            }
            // Persisted demo files that moved into a shared folder must not resurrect
            // in the demo tree from OPFS on the next visit.
            for path in &moved {
                store::forget(path);
            }
            invalidate_parent(&to);
            Ok(())
        }
        (None, None) => {
            // A move relocates the whole subtree: gate an unlisted mirrored folder the
            // way a copy is gated, and fetch a mirrored file's bytes before relocating
            // its row, as the move into a shared folder does above.
            require_listed_subtree(&from)?;
            fetch_unfetched(&from)?;
            let moved = subtree_paths(&from);
            with(|tree| tree.relocate(&from, &to))?;
            // `config::write_atomic` writes a temporary file and renames it into place, so the
            // saved copy is always the destination of a rename. The source's saved copies go
            // first (a no-op for the atomic temp, whose name OPFS never keeps), so a rename
            // between two persisted names ends with the destination's bytes saved and no copy
            // left to resurrect the source; a moved folder's persisted children are forgotten
            // the same way.
            for path in &moved {
                store::forget(path);
            }
            persist_tree(&to);
            Ok(())
        }
    }
}

/// The copy plan for a folder: every entry at or below `from`, sorted by path so a folder
/// always precedes its contents in depth-first order, each paired with the destination it
/// lands at under `to`. Depth-first matters because copying a file into a shared folder
/// drops the tree rows below that folder from the cache; a folder's whole subtree is
/// finished before anything beside it is copied, so no row still needed is dropped early.
fn dir_copy_plan(
    from: &Path,
    to: &Path,
    mut entries: Vec<(PathBuf, bool)>,
) -> Vec<(PathBuf, PathBuf, bool)> {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
        .into_iter()
        .map(|(source, is_dir)| {
            let dest = to.join(source.strip_prefix(from).unwrap_or(Path::new("")));
            (source, dest, is_dir)
        })
        .collect()
}

/// Copies a folder whole, child by child, for a direct caller of `copy`: the app never
/// asks this of a folder (it makes the folder and copies each child itself), but no caller
/// may be handed an error for a copy the per-file paths below already know how to carry.
/// The entries are snapshotted before the destination is made, the source is gated on its
/// listing as a cross-device rename is, and a failure removes the destination this copy
/// made — the app's `copy_entry` leaves a failed copy nothing behind, and so does this.
fn copy_dir(from: &Path, to: &Path) -> io::Result<u64> {
    if to.starts_with(from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{}: cannot copy a folder into itself", from.display()),
        ));
    }
    // Unconditional: the gate itself passes demo folders (nothing retained to wait for)
    // at the cost of the tree scan, and gating only shared folders let an unlisted
    // mirrored repository copy as an empty shell.
    require_listed_subtree(from)?;
    let snapshot: Vec<(PathBuf, bool)> = with(|tree| {
        tree.items
            .iter()
            .filter(|item| item.path == from || item.path.starts_with(from))
            .map(|item| (item.path.clone(), item.is_dir))
            .collect()
    });
    let plan = dir_copy_plan(from, to, snapshot);
    create_dir(to)?;
    let mut total: u64 = 0;
    for (source, dest, is_dir) in &plan {
        if source == from {
            continue;
        }
        let copied = if *is_dir {
            create_dir(dest).map(|()| 0)
        } else {
            copy(source, dest)
        };
        match copied {
            Ok(len) => total += len,
            Err(err) => {
                return Err(match remove_dir_all(to) {
                    Ok(()) => err,
                    Err(cleanup) => io::Error::new(
                        err.kind(),
                        format!("{err}; could not remove the partial copy: {cleanup}"),
                    ),
                });
            }
        }
    }
    Ok(total)
}

/// The app copies a folder by making it and copying each child here, so this is reached
/// for files; a folder from any other caller is copied whole by `copy_dir`.
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let from = normalize(from.as_ref());
    let to = normalize(to.as_ref());
    if with(|tree| tree.find(&from).is_some_and(|item| item.is_dir)) {
        return copy_dir(&from, &to);
    }
    if let Some((id, from_rel)) = grant_for(&from) {
        let (len, content, fetched) = with(|tree| -> io::Result<_> {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            Ok((item.len, item.content.clone(), item.fetched))
        })?;
        match grant_for(&to) {
            Some((to_id, to_rel)) if to_id == id => {
                with(|tree| -> io::Result<()> {
                    tree.insert(to.clone(), false, content.clone())?;
                    let item = tree.find_mut(&to).expect("just inserted");
                    item.len = len;
                    item.fetched = fetched;
                    Ok(())
                })?;
                if fetched && !content.is_empty() {
                    browser::write(id, &to_rel, &content, op_done);
                } else {
                    browser::copy_entry(id, &from_rel, &to_rel, op_done);
                }
                invalidate_parent(&to);
                Ok(len)
            }
            Some((to_id, to_rel)) => {
                // Another shared folder: there is no browser-side copy between handles,
                // so the bytes cross through here — `read` first, which asks the browser
                // for an unfetched file and surfaces `WouldBlock` until they land.
                let content = read(&from)?;
                let len = content.len() as u64;
                with(|tree| tree.insert(to.clone(), false, content.clone()))?;
                browser::write(to_id, &to_rel, &content, op_done);
                invalidate_parent(&to);
                Ok(len)
            }
            None => {
                // Copying into the demo tree needs the bytes, which a listing may not have
                // fetched yet; `read` asks the browser for them.
                let content = read(&from)?;
                let len = content.len() as u64;
                with(|tree| tree.insert(to.clone(), false, content.clone()))?;
                store::persist(&to, &content);
                Ok(len)
            }
        }
    } else if let Some((id, to_rel)) = grant_for(&to) {
        let (fetched, content) = with(|tree| -> io::Result<_> {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            Ok((item.fetched, item.content.clone()))
        })?;
        // A mirrored file's row clones empty until fetched; `read` asks for its bytes
        // and surfaces `WouldBlock` until they land, rather than copying an empty file.
        let content = if fetched { content } else { read(&from)? };
        let len = content.len() as u64;
        with(|tree| tree.insert(to.clone(), false, content.clone()))?;
        browser::write(id, &to_rel, &content, op_done);
        invalidate_parent(&to);
        Ok(len)
    } else {
        let (fetched, content) = with(|tree| -> io::Result<_> {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            Ok((item.fetched, item.content.clone()))
        })?;
        let content = if fetched { content } else { read(&from)? };
        let len = content.len() as u64;
        with(|tree| tree.insert(to.clone(), false, content.clone()))?;
        store::persist(&to, &content);
        Ok(len)
    }
}

pub fn remove_file(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        with(|tree| {
            let Some(item) = tree.find(&path) else {
                return Err(missing(&path));
            };
            if item.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    format!("{}: is a folder", path.display()),
                ));
            }
            tree.items.retain(|item| item.path != path);
            Ok(())
        })?;
        browser::remove_entry(id, &rel, false, op_done);
        invalidate_parent(&path);
        return Ok(());
    }
    with(|tree| {
        let Some(item) = tree.find(&path) else {
            return Err(missing(&path));
        };
        if item.is_dir {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{}: is a folder", path.display()),
            ));
        }
        tree.items.retain(|item| item.path != path);
        Ok(())
    })?;
    store::forget(&path);
    Ok(())
}

pub fn remove_dir_all(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{}: a shared folder cannot be removed", path.display()),
            ));
        }
        with(|tree| {
            if tree.find(&path).is_none() {
                return Err(missing(&path));
            }
            tree.items
                .retain(|item| item.path != path && !item.path.starts_with(&path));
            Ok(())
        })?;
        browser::remove_entry(id, &rel, true, op_done);
        invalidate_parent(&path);
        return Ok(());
    }
    // The demo tree's own persisted files below the folder go from OPFS too, as `remove_file`
    // forgets the one file it drops: removing only the tree rows would bring Sheath's KDL
    // files back on the next visit.
    let removed = with(|tree| -> io::Result<Vec<PathBuf>> {
        if tree.find(&path).is_none() {
            return Err(missing(&path));
        }
        Ok(tree
            .items
            .iter()
            .filter(|item| item.path == path || item.path.starts_with(&path))
            .map(|item| item.path.clone())
            .collect())
    })?;
    for removed_path in &removed {
        store::forget(removed_path);
    }
    store::forget_failed(&path);
    with(|tree| {
        tree.items
            .retain(|item| item.path != path && !item.path.starts_with(&path));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlisting_a_parent_cancels_its_grant_request_and_keeps_rows() {
        let id = 92;
        let root = PathBuf::from("/granted/unlist-test");
        state::add_grant(root.clone(), id);
        let request = state::begin_grant_request(id, "");
        with(|tree| {
            tree.insert(root.clone(), true, Vec::new())?;
            tree.insert(root.join("keep.txt"), false, b"x".to_vec())?;
            tree.listed.insert(root.clone());
            let _ = tree.begin_request(root.clone());
            Ok(())
        })
        .unwrap();

        unlist_parent(&root.join("new"));

        assert!(
            !state::has_grant_request(id, ""),
            "the parent's grant request generation is cancelled"
        );
        assert!(!state::finish_grant_request(id, "", request));
        with(|tree| {
            assert!(
                tree.find(&root.join("keep.txt")).is_some(),
                "the tree rows stay"
            );
            assert!(!tree.listed.contains(&root), "the parent is unlisted");
            assert!(
                !tree.pending.contains_key(&root),
                "the tree request is cancelled"
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn dir_copy_plan_maps_entries_under_the_destination_parents_first() {
        let entries = vec![
            (PathBuf::from("/granted/a/b.txt"), false),
            (PathBuf::from("/granted/a"), true),
            (PathBuf::from("/granted/a/sub/x.txt"), false),
            (PathBuf::from("/granted/a/sub"), true),
        ];
        let plan = dir_copy_plan(Path::new("/granted/a"), Path::new("/granted/b/a"), entries);
        assert_eq!(
            plan,
            vec![
                (
                    PathBuf::from("/granted/a"),
                    PathBuf::from("/granted/b/a"),
                    true
                ),
                (
                    PathBuf::from("/granted/a/b.txt"),
                    PathBuf::from("/granted/b/a/b.txt"),
                    false,
                ),
                (
                    PathBuf::from("/granted/a/sub"),
                    PathBuf::from("/granted/b/a/sub"),
                    true,
                ),
                (
                    PathBuf::from("/granted/a/sub/x.txt"),
                    PathBuf::from("/granted/b/a/sub/x.txt"),
                    false,
                ),
            ],
            "path order keeps a folder ahead of its contents and maps each relative path whole"
        );
    }
}
