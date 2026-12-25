//! What the open sheets do on submit: rename, move, trash, delete, extract, and go-to.
//! Split out of `sheets.rs` so each file stays readable at once; the sheets module
//! still owns opening a sheet and dispatching its submit here.

use crate::app::App;
use crate::app::files;
use crate::vfs as fs;
use std::path::{Path, PathBuf};

use super::{Sheet, batch_failure, destination_path, validate_name};

impl App {
    pub(super) fn rename_entry(&mut self, sheet: &Sheet) -> Result<(), String> {
        let Some(id) = sheet.targets.first() else {
            return Err("That item is no longer in this folder.".into());
        };
        let Some((old_path, old_name, _)) = self.entry_snapshot(id) else {
            return Err("That item is no longer in this folder.".into());
        };
        let new_name = sheet.edit.text.trim().to_owned();
        validate_name(&new_name)?;
        if new_name == old_name {
            return Ok(());
        }
        let folder = old_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.cwd.clone());
        let new_path = folder.join(&new_name);
        if fs::lexists(&new_path) {
            let same = fs::canonicalize(&new_path)
                .ok()
                .zip(fs::canonicalize(&old_path).ok())
                .is_some_and(|(a, b)| a == b);
            if !same {
                return Err(format!("An item named “{new_name}” already exists."));
            }
        }
        fs::rename(&old_path, &new_path)
            .map_err(|err| format!("Couldn’t rename “{old_name}”: {err}"))?;
        self.pending_select = Some((vec![self.id_for_made(&folder, &new_name)], true));
        self.reload();
        self.clear_error();
        Ok(())
    }

    pub(super) fn rename_many(&mut self, sheet: &Sheet) -> Result<(), String> {
        let base = sheet.edit.text.trim().to_owned();
        validate_name(&base)?;
        let items: Vec<(PathBuf, String, bool)> = sheet
            .targets
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .collect();
        if items.is_empty() {
            return Err("Those items are no longer in this folder.".into());
        }
        // Every name is worked out before the disk is touched, so a clash renames nothing.
        let width = items.len().to_string().len();
        let mut plan: Vec<(PathBuf, String)> = Vec::new();
        for (index, (path, name, is_dir)) in items.iter().enumerate() {
            let extension = if *is_dir {
                ""
            } else {
                name.rfind('.')
                    .filter(|at| *at > 0)
                    .map(|at| &name[at..])
                    .unwrap_or("")
            };
            let candidate = format!("{base} {:0width$}{extension}", index + 1);
            let target = path.with_file_name(&candidate);
            if target != *path && fs::lexists(&target) {
                return Err(format!("An item named “{candidate}” already exists."));
            }
            plan.push((path.clone(), candidate));
        }
        // Deepest first: a folder and something inside it chosen together (a search can select
        // both) rename the descendant while its path still stands, then the folder — the
        // ancestor's own rename is what would strand the descendant's planned path.
        let mut order: Vec<usize> = (0..plan.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(plan[index].0.components().count()));
        for (done, &index) in order.iter().enumerate() {
            let (path, candidate) = &plan[index];
            if let Err(err) = fs::rename(path, path.with_file_name(candidate)) {
                self.reload();
                return Err(batch_failure(
                    done,
                    plan.len(),
                    "Renamed",
                    "",
                    format!(
                        "Couldn’t rename “{}”: {err}",
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                ));
            }
        }
        // Replay the renames as paths: an ancestor folder's rename carries everything
        // under it, so a descendant's landed id must be built from its post-rename dir,
        // not the original parent the plan started from.
        let mut current: Vec<PathBuf> = plan.iter().map(|(path, _)| path.clone()).collect();
        for &index in &order {
            let from = current[index].clone();
            let to = from.with_file_name(&plan[index].1);
            for cur in &mut current {
                if let Ok(rest) = cur.strip_prefix(&from) {
                    *cur = to.join(rest);
                }
            }
        }
        self.pending_select = Some((
            plan.iter()
                .zip(&current)
                .map(|((_, name), landed)| {
                    let dir = landed
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| self.cwd.clone());
                    self.id_for_made(&dir, name)
                })
                .collect(),
            true,
        ));
        self.reload();
        self.clear_error();
        Ok(())
    }

    pub(super) fn move_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.sheet_entries(sheet)?;
        let targets: Vec<String> = sheet
            .targets
            .iter()
            .filter(|id| self.entry_snapshot(id).is_some())
            .cloned()
            .collect();
        let destination = destination_path(&sheet.edit.text, &self.cwd)?;
        self.move_targets(&targets, &destination)
    }

    pub(crate) fn move_targets(
        &mut self,
        targets: &[String],
        destination: &Path,
    ) -> Result<(), String> {
        let items: Vec<(PathBuf, String, bool)> = targets
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .collect();
        if items.is_empty() {
            return Err(if targets.len() > 1 {
                "Those items are no longer in this folder.".into()
            } else {
                "That item is no longer in this folder.".into()
            });
        }
        let destination = fs::canonicalize(destination)
            .map_err(|_| format!("“{}” isn’t a folder.", destination.display()))?;
        if !fs::is_dir(&destination) {
            return Err(format!("“{}” isn’t a folder.", destination.display()));
        }
        let many = items.len() > 1;
        // Moving an item to the folder it already sits in is nothing to do, not a collision
        // with itself: the sheet opens prefilled with that folder, and submitting it unchanged
        // must not refuse.
        let items: Vec<(PathBuf, String, bool)> = items
            .into_iter()
            .filter(|(path, _, _)| {
                !path
                    .parent()
                    .is_some_and(|dir| files::same_folder(dir, &destination))
            })
            .collect();
        // A folder and something inside it chosen together move once, under the folder: the
        // descendant's own move would fail on the path the folder's move took away.
        let items = files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        let mut planned: Vec<String> = Vec::new();
        for (path, name, _) in &items {
            if files::into_itself(path, &destination) {
                return Err(if many {
                    format!("The folder “{name}” can’t move into itself or one of its folders.")
                } else {
                    "A folder can’t move into itself or one of its folders.".into()
                });
            }
            let folded = files::folded_name(name);
            if fs::lexists(&destination.join(name)) {
                return Err(format!(
                    "An item named “{name}” already exists in “{}”.",
                    destination.display()
                ));
            }
            if planned.contains(&folded) {
                return Err(format!(
                    "Two items named “{name}” can’t both land in “{}”.",
                    destination.display()
                ));
            }
            planned.push(folded);
        }
        let total = items.len();
        for (done, (path, name, _)) in items.iter().enumerate() {
            if let Err(err) = files::rename_or_copy(path, &destination.join(name)) {
                // Stop at the first failure, but reload first: the items already moved are
                // gone from here, and leaving the old listing up would show them still
                // sitting there beside the error.
                self.reload();
                return Err(batch_failure(
                    done,
                    total,
                    "Moved",
                    "",
                    format!("Couldn’t move “{name}”: {err}"),
                ));
            }
        }
        self.reload();
        self.clear_error();
        Ok(())
    }

    pub(super) fn trash_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.sheet_entries(sheet)?;
        self.trash_targets(&sheet.targets)
    }

    pub(super) fn trash_targets(&mut self, targets: &[String]) -> Result<(), String> {
        let items: Vec<(PathBuf, String, bool)> = targets
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .collect();
        if items.is_empty() {
            return Err(if targets.len() > 1 {
                "Those items are no longer in this folder.".into()
            } else {
                "That item is no longer in this folder.".into()
            });
        }
        // A folder and something inside it chosen together go once, under the folder.
        let items = files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        let total = items.len();
        for (done, (path, name, _)) in items.iter().enumerate() {
            // A browser tab has no system Trash, so the web build removes the item instead.
            #[cfg(not(target_arch = "wasm32"))]
            let removed = trash::delete(path)
                .map_err(|err| format!("Couldn’t move “{name}” to the Trash: {err}"));
            #[cfg(target_arch = "wasm32")]
            let removed =
                fs::remove_all(path).map_err(|err| format!("Couldn’t delete “{name}”: {err}"));
            if let Err(failure) = removed {
                // Stop at the first failure, but reload first: the items already moved are
                // gone from this folder, and leaving the old listing up would show them
                // still sitting there beside the error.
                self.reload();
                return Err(batch_failure(
                    done,
                    total,
                    if cfg!(target_arch = "wasm32") {
                        "Deleted"
                    } else {
                        "Moved"
                    },
                    if cfg!(target_arch = "wasm32") {
                        ""
                    } else {
                        " to Trash"
                    },
                    failure,
                ));
            }
        }
        self.reload();
        self.clear_error();
        Ok(())
    }

    pub(super) fn delete_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.sheet_entries(sheet)?;
        self.delete_targets(&sheet.targets)
    }

    pub(super) fn delete_targets(&mut self, targets: &[String]) -> Result<(), String> {
        let items: Vec<(PathBuf, String, bool)> = targets
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .collect();
        if items.is_empty() {
            return Err(if targets.len() > 1 {
                "Those items are no longer in this folder.".into()
            } else {
                "That item is no longer in this folder.".into()
            });
        }
        // A folder and something inside it chosen together go once, under the folder.
        let items = files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        let total = items.len();
        for (done, (path, name, is_dir)) in items.iter().enumerate() {
            // A link to a folder is removed as a link: following it would delete the target's
            // contents instead of the row that was chosen.
            let removed = if fs::is_symlink(path) || !*is_dir {
                fs::remove_file(path)
            } else {
                fs::remove_dir_all(path)
            };
            if let Err(err) = removed {
                // Stop at the first failure, but reload first: the items already deleted are
                // gone from this folder, and leaving the old listing up would show them still
                // sitting there beside the error.
                self.reload();
                return Err(batch_failure(
                    done,
                    total,
                    "Deleted",
                    "",
                    format!("Couldn’t delete “{name}”: {err}"),
                ));
            }
        }
        self.reload();
        self.clear_error();
        Ok(())
    }

    /// Writes the chosen archive entries out to the destination folder, keeping each entry's
    /// name (numbered only where the name is taken, as a paste numbers). The archive itself
    /// is untouched — extraction is the one write an archive allows, because it writes
    /// beside it, not in it.
    pub(super) fn extract_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = sheet;
            Err("Archives open only in the desktop build.".into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sheet_entries(sheet)?;
            let destination = destination_path(&sheet.edit.text, &self.cwd)?;
            if !fs::is_dir(&destination) {
                return Err(format!("“{}” isn’t a folder.", destination.display()));
            }
            let mut plan: Vec<(String, String, bool)> = Vec::new();
            for id in &sheet.targets {
                let Some((path, name, is_dir)) = self.entry_snapshot(id) else {
                    continue;
                };
                let Some(inner) = self.archive_inner(&path) else {
                    continue;
                };
                plan.push((inner, name, is_dir));
            }
            if plan.is_empty() {
                return Err("Those items are no longer in this archive.".into());
            }
            // A folder and something inside it chosen together (a search can select both)
            // extract once, under the folder: the descendant's own copy would stray to the
            // destination's top level. Only a selected directory suppresses its
            // descendants — a selected file that merely shares a prefix (`match` beside
            // `match/match.txt`) leaves the descendant to extract on its own. The inner
            // paths are virtual, but the component rule is the same one the disk batches use.
            let plan = files::without_descendants(
                &plan,
                |(inner, _, _)| Path::new(inner.as_str()),
                |(_, _, is_dir)| *is_dir,
            );
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| "That archive is no longer open.".to_owned())?;
            let total = plan.len();
            for (done, (inner, name, is_dir)) in plan.iter().enumerate() {
                let new_name = files::paste_name(&destination, name, *is_dir);
                if let Err(failure) = archive.write_entry(inner, &destination.join(&new_name)) {
                    self.reload();
                    return Err(batch_failure(done, total, "Extracted", "", failure));
                }
            }
            // No selection is owed: the made items are outside the archive on screen, and
            // their bare names could re-select a same-named archive entry instead.
            self.reload();
            self.clear_error();
            Ok(())
        }
    }

    pub(super) fn go_to(&mut self, sheet: &Sheet) -> Result<(), String> {
        let destination = destination_path(&sheet.edit.text, &self.cwd)?;
        if fs::is_file(&destination) {
            // A file path goes to the file, as the command line's does: its folder opens with
            // the file chosen.
            let name = destination
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent = destination
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.cwd.clone());
            // Same-folder navigation only reloads, so an active search would survive and
            // filter the revealed file out of its own results: clear it first (a
            // different folder's show() clears it anyway).
            if parent == self.cwd {
                self.search.clear();
            }
            self.navigate(parent);
            self.pending_select = Some((vec![crate::app::entry::row_id(None, &name)], true));
            return Ok(());
        }
        if !fs::is_dir(&destination) {
            return Err(format!("“{}” isn’t a folder.", destination.display()));
        }
        self.navigate(destination);
        Ok(())
    }
}
