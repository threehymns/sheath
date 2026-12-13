//! Planning and executing one paste batch on the transfer worker: the synchronous
//! paste's own planning and execution, moved off the press's frame.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::super::files::{self, Clipboard};

/// Plans and executes one paste batch: the synchronous paste's own planning and execution,
/// unchanged, run where the frame does not wait for it. The cut-spending clipboard rewrite
/// and `finish_paste` stay on the landing frame (`land_paste`), which needs the frame's
/// `Tx` and `App`.
pub(super) fn execute_paste(
    clipboard: &Clipboard,
    destination: &Path,
    dest_stamp: files::SourceStamp,
) -> (Vec<(PathBuf, String)>, Vec<PathBuf>, Option<String>) {
    use crate::vfs as fs;

    // The destination the press chose, or a replacement folder at its path: refuse
    // the batch whole before anything is planned against the wrong folder.
    if !files::stamp_matches(dest_stamp, destination) {
        return (
            Vec::new(),
            Vec::new(),
            Some("The destination folder changed since the paste was requested.".to_owned()),
        );
    }
    let mut made: Vec<(PathBuf, String)> = Vec::new();
    let mut affected: Vec<PathBuf> = Vec::new();
    let mut error = None;
    // Sources stepped over without landing: gone, replaced while the request queued,
    // or (for a cut) already here. When every source is one of these the paste landed
    // nothing, which is an error.
    let mut missing: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    let mut already_here: Vec<String> = Vec::new();
    // The stamp a source carried when the press accepted the request, for the
    // planning and execution checks below.
    let stamp = |index: usize| clipboard.sources.get(index).copied().flatten();
    let fresh = |path: &Path, index: usize| files::stamp_matches(stamp(index), path);
    let label = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    };
    let quoted = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("“{name}”"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // The whole batch is planned before anything moves: every (source, target name) pair
    // is settled — gone and already-here sources stepped over, a folder headed into
    // itself refused, a cut's collisions named — so a batch that cannot land whole
    // lands nothing, rather than stopping halfway with the earlier items already moved.
    // A folder and something inside it held together land once, under the folder.
    // One `symlink_metadata` per source answers every planning question
    // below: existence (`lexists` is that call succeeding), whether the
    // source can anchor a descendant drop (a real folder — its own
    // metadata is a folder and it is not a link, the same answer the pair
    // `is_dir && !is_symlink` gave), and the into-itself check. The
    // destination is canonicalized once here and threaded through both
    // checks, instead of once per source per check.
    let canon_destination = fs::canonicalize(destination).ok();
    let metas: Vec<Option<fs::Metadata>> = clipboard
        .paths
        .iter()
        .map(|path| fs::symlink_metadata(path).ok())
        .collect();
    // Paired with its row in `metas` so the descendant drop below can ask
    // after each path's own stat without borrowing the path list through
    // an index the helper's path closure would have to close over.
    let indexed: Vec<(PathBuf, usize)> = clipboard
        .paths
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, path)| (path, index))
        .collect();
    // A parent anchors (and so suppresses) its selected descendants only while it
    // is still the entry the press chose: a stale parent is refused at planning
    // below, and must not take an explicitly selected, still-fresh child down with
    // it — the child lands on its own, under the current folder at its path.
    let kept = files::without_descendants(
        &indexed,
        |(path, _)| path.as_path(),
        |(path, index)| {
            metas[*index]
                .as_ref()
                .is_some_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
                && fresh(path, *index)
        },
    );
    let mut plan: Vec<(PathBuf, String, files::SourceStamp)> = Vec::new();
    if clipboard.cut {
        let mut claimed: HashSet<String> = HashSet::new();
        let mut existing: Vec<String> = Vec::new();
        let mut duplicates: Vec<String> = Vec::new();
        for (path, index) in &kept {
            let Some(meta) = metas[*index].as_ref() else {
                missing.push(label(path));
                continue;
            };
            if !fresh(path, *index) {
                stale.push(label(path));
                continue;
            }
            if path.parent().is_some_and(|dir| {
                files::same_folder_canon(dir, destination, canon_destination.as_deref())
            }) {
                already_here.push(label(path));
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                missing.push(label(path));
                continue;
            };
            if files::into_itself_canon(path, destination, canon_destination.as_deref(), meta) {
                error = Some("A folder can’t move into itself or one of its folders.".to_owned());
                continue;
            }
            if fs::lexists(&destination.join(&name)) {
                if !existing.contains(&name) {
                    existing.push(name.clone());
                }
            } else if claimed.contains(&files::folded_name(&name)) && !duplicates.contains(&name) {
                duplicates.push(name.clone());
            }
            claimed.insert(files::folded_name(&name));
            plan.push((path.clone(), name, stamp(*index)));
        }
        if error.is_none() && (!existing.is_empty() || !duplicates.is_empty()) {
            let mut parts = Vec::new();
            if existing.len() == 1 {
                parts.push(format!(
                    "An item named {} already exists in “{}”.",
                    quoted(&existing),
                    destination.display()
                ));
            } else if !existing.is_empty() {
                parts.push(format!(
                    "Items named {} already exist in “{}”.",
                    quoted(&existing),
                    destination.display()
                ));
            }
            if duplicates.len() == 1 {
                parts.push(format!(
                    "Two items named {} can’t both land in “{}”.",
                    quoted(&duplicates),
                    destination.display()
                ));
            } else if !duplicates.is_empty() {
                parts.push(format!(
                    "Items named {} can’t all land in “{}”.",
                    quoted(&duplicates),
                    destination.display()
                ));
            }
            error = Some(parts.join(" "));
        }
    } else {
        let mut claimed: HashSet<String> = HashSet::new();
        let existing = files::exact_listing(destination);
        for (path, index) in &kept {
            let Some(meta) = metas[*index].as_ref() else {
                missing.push(label(path));
                continue;
            };
            if !fresh(path, *index) {
                stale.push(label(path));
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                missing.push(label(path));
                continue;
            };
            if files::into_itself_canon(path, destination, canon_destination.as_deref(), meta) {
                error = Some("A folder can’t copy into itself or one of its folders.".to_owned());
                break;
            }
            // Numbered against the names this batch has already claimed, not only the
            // disk: planned arrivals are not there yet to be found. The claims are folded
            // names, so `Notes.txt` and `notes.txt` in one batch number apart instead of
            // the second overwriting the first on a volume that folds case.
            // Naming asks after the folder a link points at, which the
            // link's own metadata cannot say: only a link pays that extra
            // follow, every other source answers from the one stat above.
            let is_dir = if meta.file_type().is_symlink() {
                fs::is_dir(path)
            } else {
                meta.is_dir()
            };
            let new_name =
                files::paste_name_claimed_snapshot(destination, &name, is_dir, &claimed, &existing);
            claimed.insert(files::folded_name(&new_name));
            plan.push((path.clone(), new_name, stamp(*index)));
        }
    }
    if error.is_none() {
        for (path, name, expect) in &plan {
            if !files::stamp_matches(dest_stamp, destination) {
                error = Some(
                    "The destination folder changed since the paste was requested."
                        .to_owned(),
                );
                break;
            }
            // Rechecked per item, not only at planning: an earlier item's move took
            // time in which this source's path could have been given to a replacement
            // (the guarded move rechecks again before its cross-volume removal).
            if !files::stamp_matches(*expect, path) {
                error = Some(format!(
                    "Couldn’t {} “{}”: {}",
                    if clipboard.cut { "move" } else { "copy" },
                    label(path),
                    files::stale_source()
                ));
                break;
            }
            let target = destination.join(name);
            let moved = if clipboard.cut {
                files::rename_or_copy_checked(path, &target, *expect, true)
            } else {
                files::copy_entry(path, &target)
            };
            match moved {
                Ok(()) => {
                    made.push((destination.to_path_buf(), name.clone()));
                    if !affected.iter().any(|dir| dir.as_path() == destination) {
                        affected.push(destination.to_path_buf());
                    }
                    if clipboard.cut
                        && let Some(parent) = path.parent()
                        && !affected.iter().any(|dir| dir.as_path() == parent)
                    {
                        affected.push(parent.to_path_buf());
                    }
                }
                Err(err) => {
                    // A cross-volume move whose copy landed but whose source removal
                    // failed leaves a whole copy at the target: that folder changed
                    // even though the item did not move successfully, so the landing
                    // refreshes it (the error stands, above the refresh).
                    if fs::lexists(&target)
                        && !affected.iter().any(|dir| dir.as_path() == destination)
                    {
                        affected.push(destination.to_path_buf());
                    }
                    // The removal side may have changed the source folder tree
                    // before failing partway (some entries already gone): refresh
                    // the source's own folder and its parent too, like the
                    // destination above.
                    if clipboard.cut {
                        if let Some(parent) = path.parent()
                            && !affected.iter().any(|dir| dir.as_path() == parent)
                        {
                            affected.push(parent.to_path_buf());
                        }
                        if fs::symlink_metadata(path).is_ok_and(|meta| {
                            meta.is_dir() && !meta.file_type().is_symlink()
                        }) && !affected.iter().any(|dir| dir.as_path() == path)
                        {
                            affected.push(path.clone());
                        }
                    }
                    error = Some(format!(
                        "Couldn’t {} “{}”: {err}",
                        if clipboard.cut { "move" } else { "copy" },
                        label(path)
                    ));
                    break;
                }
            }
        }
    }
    // A stale source is reported even when other items landed: the batch is then
    // incomplete, and the landing must not spend it as a clean cut (the moves that
    // did land stay in `made` either way). Missing and already-here sources keep
    // the older rule — stepped over silently unless nothing landed at all.
    if error.is_none() {
        let mut parts = Vec::new();
        if made.is_empty() && !missing.is_empty() {
            parts.push(format!(
                "{} no longer {}.",
                quoted(&missing),
                if missing.len() == 1 {
                    "exists"
                } else {
                    "exist"
                }
            ));
        }
        if !stale.is_empty() {
            parts.push(format!(
                "{} changed since the paste was requested.",
                quoted(&stale)
            ));
        }
        if made.is_empty() && !already_here.is_empty() {
            parts.push(format!(
                "{} {} already in this folder.",
                quoted(&already_here),
                if already_here.len() == 1 { "is" } else { "are" }
            ));
        }
        if !parts.is_empty() {
            error = Some(parts.join(" "));
        }
    }
    (made, affected, error)
}
