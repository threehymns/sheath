//! Copying files and folders in the browser tree.

use super::super::state::op_done;
use super::{
    browser, create_dir, grant_for, invalidate_parent, missing, normalize, read, remove_dir_all,
    require_listed_subtree, with,
};
use std::io;
use std::path::{Path, PathBuf};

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
        tree.iter()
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
                let _ = remove_dir_all(to);
                return Err(err);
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
        let (len, content, fetched) = with(|tree| {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            if item.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{}: is a folder", from.display()),
                ));
            }
            Ok((item.len, item.content.clone(), item.fetched))
        })?;
        match grant_for(&to) {
            Some((to_id, to_rel)) if to_id == id => {
                // The app's wasm `copy_file` refuses a taken name before calling here. Do the
                // same before the browser write so a direct caller cannot cause the side effect
                // and the tree never ends up with two rows at one path.
                if with(|tree| tree.find(&to).is_some()) {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("{}: already exists", to.display()),
                    ));
                }
                if fetched && !content.is_empty() {
                    browser::write(id, &to_rel, &content, op_done);
                } else {
                    browser::copy_entry(id, &from_rel, &to_rel, op_done);
                }
                with(|tree| tree.insert_file(to.clone(), content, fetched))?;
                invalidate_parent(&to);
                Ok(len)
            }
            Some((to_id, to_rel)) => {
                // Another shared folder: there is no browser-side copy between handles,
                // so the bytes cross through here — `read` first, which asks the browser
                // for an unfetched file and surfaces `WouldBlock` until they land.
                let content = read(&from)?;
                let len = content.len() as u64;
                browser::write(to_id, &to_rel, &content, op_done);
                with(|tree| tree.insert(to.clone(), false, content))?;
                invalidate_parent(&to);
                Ok(len)
            }
            None => {
                // Copying into the demo tree needs the bytes, which a listing may not have
                // fetched yet; `read` asks the browser for them.
                let content = read(&from)?;
                let len = content.len() as u64;
                with(|tree| tree.insert(to, false, content))?;
                Ok(len)
            }
        }
    } else if let Some((id, to_rel)) = grant_for(&to) {
        let (fetched, content) = with(|tree| {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            if item.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{}: is a folder", from.display()),
                ));
            }
            Ok((item.fetched, item.content.clone()))
        })?;
        // A mirrored file's row clones empty until fetched; `read` asks for its bytes
        // and surfaces `WouldBlock` until they land, rather than copying an empty file.
        let content = if fetched { content } else { read(&from)? };
        browser::write(id, &to_rel, &content, op_done);
        let len = content.len() as u64;
        with(|tree| tree.insert(to.clone(), false, content))?;
        invalidate_parent(&to);
        Ok(len)
    } else {
        let (fetched, content) = with(|tree| {
            let item = tree.find(&from).ok_or_else(|| missing(&from))?;
            if item.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{}: is a folder", from.display()),
                ));
            }
            Ok((item.fetched, item.content.clone()))
        })?;
        let content = if fetched { content } else { read(&from)? };
        let len = content.len() as u64;
        with(|tree| tree.insert(to, false, content))?;
        Ok(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
