//! Removing files and folders from the browser tree.

use super::super::state::op_done;
use super::{browser, grant_for, invalidate_parent, missing, normalize, store, with};
use std::io;
use std::path::{Path, PathBuf};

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
            tree.remove_path(&path);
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
        tree.remove_path(&path);
        Ok(())
    })?;
    store::forget(&path);
    Ok(())
}

#[allow(dead_code)]
pub fn remove_dir(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        with(|tree| {
            let Some(item) = tree.find(&path) else {
                return Err(missing(&path));
            };
            if !item.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{}: not a folder", path.display()),
                ));
            }
            if !tree.children(&path).is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::DirectoryNotEmpty,
                    format!("{}: the folder is not empty", path.display()),
                ));
            }
            tree.remove_path(&path);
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
        if !item.is_dir {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{}: not a folder", path.display()),
            ));
        }
        if !tree.children(&path).is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::DirectoryNotEmpty,
                format!("{}: the folder is not empty", path.display()),
            ));
        }
        tree.remove_path(&path);
        Ok(())
    })
}

pub fn remove_dir_all(path: &Path) -> io::Result<()> {
    let path = normalize(path);
    if let Some((id, rel)) = grant_for(&path) {
        with(|tree| {
            if tree.find(&path).is_none() {
                return Err(missing(&path));
            }
            tree.remove_subtree(&path, true);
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
            .iter()
            .filter(|item| item.path == path || item.path.starts_with(&path))
            .map(|item| item.path.clone())
            .collect())
    })?;
    for removed_path in &removed {
        store::forget(removed_path);
    }
    with(|tree| {
        tree.remove_subtree(&path, true);
        Ok(())
    })
}
