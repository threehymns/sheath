use crate::app::App;
use crate::vfs as fs;
use rune::{TextEdit, Tx};
use std::path::{Path, PathBuf};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetKind {
    Rename,
    RenameMany,
    RenamePlace,
    Move,
    Trash,
    Delete,
    Navigate,
    Extract,
}

pub struct Sheet {
    pub kind: SheetKind,
    pub targets: Vec<String>,
    pub name: String,
    pub edit: TextEdit,
    pub error: Option<String>,
}

impl Sheet {
    pub fn many(&self) -> bool {
        self.targets.len() > 1
    }
}

/// The message for a batch that stopped at its first failure: how many already finished,
/// then the failure itself. Nothing finished keeps the plain single-item message. `verb` and
/// `rest` spell the finished half — "Moved 2 of 5 to Trash", "Copied 1 of 3".
pub(super) fn batch_failure(
    done: usize,
    total: usize,
    verb: &str,
    rest: &str,
    failure: String,
) -> String {
    if done == 0 {
        return failure;
    }
    format!("{verb} {done} of {total}{rest}; 1 failed: {failure}")
}

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    if name == "." || name == ".." {
        return Err("That name is reserved.".into());
    }
    if name.contains('/') || name.contains('\\') {
        return Err("Names can’t contain / or \\.".into());
    }
    if name.contains('\0') {
        return Err("That name contains an invalid character.".into());
    }
    #[cfg(target_os = "windows")]
    if let Some(problem) = windows_name_problem(name) {
        return Err(problem.into());
    }
    Ok(())
}

/// What Windows would refuse or silently rewrite in `name`, beyond the checks every platform
/// makes: a trailing dot or space (dropped by the filesystem, so two typed names could land as
/// one), the punctuation Windows forbids in a name, and the reserved device names — judged on
/// the stem before the first dot, so `con.txt` is reserved too. Compiled under test on every
/// platform so the rule is exercised where it does not run.
#[cfg(any(target_os = "windows", test))]
fn windows_name_problem(name: &str) -> Option<&'static str> {
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("Names can’t end with a dot or a space on Windows.");
    }
    if name
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (c as u32) < 32)
    {
        return Some("That name contains an invalid character.");
    }
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let upper = stem.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0');
    if reserved {
        return Some("That name is reserved.");
    }
    None
}

/// Whether renaming `old_path` to `new_path` lands on a free name: a name already held by
/// another entry refuses, while the same entry spelled another way (a case-only rename on a
/// folding volume) passes.
pub(super) fn rename_target_free(old_path: &Path, new_path: &Path) -> bool {
    if !fs::lexists(new_path) {
        return true;
    }
    fs::canonicalize(new_path)
        .ok()
        .zip(fs::canonicalize(old_path).ok())
        .is_some_and(|(a, b)| a == b)
}

/// `path` with its `.` and `..` steps resolved lexically: a destination typed with `..`
/// lands on the folder it names, so crumbs, Up and prefix checks see the same spelling the
/// disk does. A `..` at the root stays at the root.
fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = path.is_absolute();
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn destination_path(raw: &str, cwd: &Path) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Enter a destination folder.".into());
    }
    let home = || home_dir().ok_or_else(|| "Your home folder isn’t available.".to_owned());
    let expanded = if raw == "~" {
        home()?
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        home()?.join(rest)
    } else {
        PathBuf::from(raw)
    };
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    Ok(normalize_path(&joined))
}

impl App {
    pub fn begin_rename(&mut self) {
        if self.archive_read_only() {
            return;
        }
        let ids = self.selected_ids();
        if ids.len() > 1 {
            // Several rows rename together: one name, numbered in the order they read.
            let mut edit = TextEdit::new("Item".to_owned());
            edit.set_selection(0, edit.text.len());
            edit.focused = true;
            self.sheet = Some(Sheet {
                kind: SheetKind::RenameMany,
                targets: ids,
                name: String::new(),
                edit,
                error: None,
            });
            return;
        }
        let [id] = ids.as_slice() else {
            return;
        };
        let Some((_, name, is_dir)) = self.entry_snapshot(id) else {
            return;
        };
        // A file's extension usually stays, so the field starts on the name before it; a folder
        // name has no extension to keep.
        let stem = if is_dir {
            name.len()
        } else {
            name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len())
        };
        let mut edit = TextEdit::new(name.clone());
        edit.set_selection(0, stem);
        edit.focused = true;
        self.sheet = Some(Sheet {
            kind: SheetKind::Rename,
            targets: vec![id.clone()],
            name,
            edit,
            error: None,
        });
    }

    /// Opens the extract sheet for the chosen archive entries: where they land on disk is
    /// the one question the read-only archive cannot answer itself. The folder beside the
    /// archive is the offered start.
    pub fn begin_extract(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self.in_archive() {
                return;
            }
            let targets = self.selected_ids();
            let Some(name) = self.sheet_name(&targets) else {
                return;
            };
            let start = self
                .archive
                .as_ref()
                .and_then(|archive| archive.file.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| self.cwd.clone());
            let mut edit = TextEdit::new(start.display().to_string());
            edit.set_selection(0, edit.text.len());
            edit.focused = true;
            self.sheet = Some(Sheet {
                kind: SheetKind::Extract,
                targets,
                name,
                edit,
                error: None,
            });
        }
    }

    pub fn begin_move(&mut self) {
        if self.archive_read_only() {
            return;
        }
        let targets = self.selected_ids();
        let Some(name) = self.sheet_name(&targets) else {
            return;
        };
        // The offered destination is where the items already are when they share a folder —
        // for search hits below the folder on screen that is their own folder, not the root
        // the search ran from, so submitting unchanged stays a no-op for them too.
        let mut shared_parent: Option<PathBuf> = None;
        let mut all_share_parent = true;
        for id in &targets {
            if let Some((path, _, _)) = self.entry_snapshot(id)
                && let Some(parent) = path.parent()
            {
                match &shared_parent {
                    None => shared_parent = Some(parent.to_path_buf()),
                    Some(first) if first.as_path() != parent => {
                        all_share_parent = false;
                        break;
                    }
                    Some(_) => {}
                }
            }
        }
        let start = if all_share_parent {
            shared_parent.unwrap_or_else(|| self.cwd.clone())
        } else {
            self.cwd.clone()
        };
        let mut edit = TextEdit::new(start.display().to_string());
        edit.set_selection(0, edit.text.len());
        edit.focused = true;
        self.sheet = Some(Sheet {
            kind: SheetKind::Move,
            targets,
            name,
            edit,
            error: None,
        });
    }

    fn begin_removal(&mut self, kind: SheetKind, confirm: bool) {
        if self.archive_read_only() {
            return;
        }
        let targets = self.selected_ids();
        let Some(name) = self.sheet_name(&targets) else {
            return;
        };
        if !confirm {
            let result = match kind {
                SheetKind::Trash => self.trash_targets(&targets),
                SheetKind::Delete => self.delete_targets(&targets),
                _ => unreachable!("only Trash and Delete ask before removing"),
            };
            if let Err(message) = result {
                if self.is_scanning() {
                    self.deferred_error = Some((self.cwd.clone(), message.clone()));
                }
                self.error = Some(message);
            }
            return;
        }
        self.sheet = Some(Sheet {
            kind,
            targets,
            name,
            edit: TextEdit::new(""),
            error: None,
        });
    }

    pub fn begin_trash(&mut self) {
        let confirm = self.config.confirm_trash;
        self.begin_removal(SheetKind::Trash, confirm);
    }

    pub fn begin_delete(&mut self) {
        let confirm = self.config.confirm_delete;
        self.begin_removal(SheetKind::Delete, confirm);
    }

    pub fn begin_go_to(&mut self) {
        let mut edit = TextEdit::new(self.cwd.display().to_string());
        edit.set_selection(0, edit.text.len());
        edit.focused = true;
        self.sheet = Some(Sheet {
            kind: SheetKind::Navigate,
            targets: Vec::new(),
            name: String::new(),
            edit,
            error: None,
        });
    }

    fn sheet_name(&self, targets: &[String]) -> Option<String> {
        match targets {
            [] => None,
            [id] => self.entry_name(id).map(str::to_owned),
            many => Some(format!("{} items", many.len())),
        }
    }

    pub fn close_sheet(&mut self) {
        self.sheet = None;
    }

    pub fn sheet_edit(&mut self) -> &mut TextEdit {
        &mut self
            .sheet
            .as_mut()
            .expect("the open sheet has a field")
            .edit
    }

    pub fn submit_sheet(&mut self, _tx: &mut Tx) {
        let Some(sheet) = self.sheet.take() else {
            return;
        };
        let result = match sheet.kind {
            SheetKind::Rename => self.rename_entry(&sheet),
            SheetKind::RenameMany => self.rename_many(&sheet),
            SheetKind::RenamePlace => self.rename_place_on_disk(&sheet),
            SheetKind::Move => self.move_entries(&sheet),
            SheetKind::Trash => self.trash_entries(&sheet),
            SheetKind::Delete => self.delete_entries(&sheet),
            SheetKind::Navigate => self.go_to(&sheet),
            SheetKind::Extract => self.extract_entries(&sheet),
        };
        if let Err(message) = result {
            let refocus = sheet.kind != SheetKind::Trash;
            let mut sheet = sheet;
            sheet.error = Some(message);
            sheet.edit.focused = refocus;
            self.sheet = Some(sheet);
        }
    }

    fn entries_for(&self, targets: &[String]) -> Result<Vec<(PathBuf, String, bool)>, String> {
        let items: Vec<_> = targets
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
        Ok(items)
    }

    fn rename_entry(&mut self, sheet: &Sheet) -> Result<(), String> {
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
        if !rename_target_free(&old_path, &new_path) {
            return Err(format!("An item named “{new_name}” already exists."));
        }
        fs::rename(&old_path, &new_path)
            .map_err(|err| format!("Couldn’t rename “{old_name}”: {err}"))?;
        self.pending_select = Some((vec![self.id_for_made(&folder, &new_name)], true));
        self.reload();
        self.clear_error();
        Ok(())
    }

    fn rename_many(&mut self, sheet: &Sheet) -> Result<(), String> {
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

    fn move_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.entries_for(&sheet.targets)?;
        let destination = destination_path(&sheet.edit.text, &self.cwd)?;
        self.move_targets(&sheet.targets, &destination)
    }

    pub(super) fn move_targets(
        &mut self,
        targets: &[String],
        destination: &Path,
    ) -> Result<(), String> {
        let items = self.entries_for(targets)?;
        let destination = fs::canonicalize(destination)
            .map_err(|_| format!("“{}” isn’t a folder.", destination.display()))?;
        if !fs::is_dir(&destination) {
            return Err(format!("“{}” isn’t a folder.", destination.display()));
        }
        let many = items.len() > 1;
        // A folder and something inside it chosen together move once, under the folder: the
        // descendant's own move would fail on the path the folder's move took away. Remove
        // descendants before dropping same-folder items, so a folder already in the
        // destination still suppresses its descendant instead of letting it move out.
        let items = super::files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        // Moving an item to the folder it already sits in is nothing to do, not a collision
        // with itself: the sheet opens prefilled with that folder, and submitting it unchanged
        // must not refuse.
        let items: Vec<(PathBuf, String, bool)> = items
            .into_iter()
            .filter(|(path, _, _)| {
                !path
                    .parent()
                    .is_some_and(|dir| super::files::same_folder(dir, &destination))
            })
            .collect();
        let mut planned: Vec<String> = Vec::new();
        for (path, name, _) in &items {
            if super::files::into_itself(path, &destination) {
                return Err(if many {
                    format!("The folder “{name}” can’t move into itself or one of its folders.")
                } else {
                    "A folder can’t move into itself or one of its folders.".into()
                });
            }
            let folded = super::files::folded_name(name);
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
            if let Err(err) = super::files::rename_or_copy(path, &destination.join(name)) {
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

    fn trash_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.trash_targets(&sheet.targets)
    }

    fn trash_targets(&mut self, targets: &[String]) -> Result<(), String> {
        self.remove_targets(
            targets,
            |path, name, _| {
                // A browser tab has no system Trash, so the web build removes the item instead.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    trash::delete(path)
                        .map_err(|err| format!("Couldn’t move “{name}” to the Trash: {err}"))
                }
                #[cfg(target_arch = "wasm32")]
                {
                    fs::remove_all(path).map_err(|err| format!("Couldn’t delete “{name}”: {err}"))
                }
            },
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
        )
    }

    fn delete_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        self.delete_targets(&sheet.targets)
    }

    fn delete_targets(&mut self, targets: &[String]) -> Result<(), String> {
        self.remove_targets(
            targets,
            |path, name, is_dir| {
                // A link to a folder is removed as a link: following it would delete the
                // target's contents instead of the row that was chosen.
                let removed = if fs::is_symlink(path) || !is_dir {
                    fs::remove_file(path)
                } else {
                    fs::remove_dir_all(path)
                };
                removed.map_err(|err| format!("Couldn’t delete “{name}”: {err}"))
            },
            "Deleted",
            "",
        )
    }

    fn remove_targets(
        &mut self,
        targets: &[String],
        remove: impl Fn(&Path, &str, bool) -> Result<(), String>,
        verb: &str,
        rest: &str,
    ) -> Result<(), String> {
        let items = self.entries_for(targets)?;
        // A folder and something inside it chosen together go once, under the folder.
        let items = super::files::without_descendants(
            &items,
            |(path, _, _)| path.as_path(),
            |(_, _, is_dir)| *is_dir,
        );
        let total = items.len();
        for (done, (path, name, is_dir)) in items.iter().enumerate() {
            if let Err(failure) = remove(path, name, *is_dir) {
                // Stop at the first failure, but reload first: the items already removed are
                // gone from this folder, and leaving the old listing up would show them still
                // sitting there beside the error.
                self.reload();
                return Err(batch_failure(done, total, verb, rest, failure));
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
    fn extract_entries(&mut self, sheet: &Sheet) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = sheet;
            Err("Archives open only in the desktop build.".into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.entries_for(&sheet.targets)?;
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
            let plan = super::files::without_descendants(
                &plan,
                |(inner, _, _)| Path::new(inner.as_str()),
                |(_, _, is_dir)| *is_dir,
            );
            let total = plan.len();
            let batch = {
                let archive = self
                    .archive
                    .as_ref()
                    .ok_or_else(|| "That archive is no longer open.".to_owned())?;
                if archive.can_extract_regular_batch(&plan) {
                    Some(archive.write_regular_entries(&plan, &destination))
                } else {
                    None
                }
            };
            if let Some(result) = batch {
                self.reload();
                return match result {
                    Ok(()) => {
                        self.clear_error();
                        Ok(())
                    }
                    Err((done, failure)) => {
                        Err(batch_failure(done, total, "Extracted", "", failure))
                    }
                };
            }
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| "That archive is no longer open.".to_owned())?;
            for (done, (inner, name, is_dir)) in plan.iter().enumerate() {
                let new_name = super::files::paste_name(&destination, name, *is_dir);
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

    fn go_to(&mut self, sheet: &Sheet) -> Result<(), String> {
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
            self.pending_select = Some((vec![super::entry::row_id(None, &name)], true));
            return Ok(());
        }
        if !fs::is_dir(&destination) {
            return Err(format!("“{}” isn’t a folder.", destination.display()));
        }
        self.navigate(destination);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{batch_failure, destination_path, normalize_path, windows_name_problem};
    use std::path::{Path, PathBuf};

    #[test]
    fn destination_paths_resolve_dot_and_dot_dot_steps() {
        let cwd = Path::new("/home/me/project");
        assert_eq!(
            destination_path("alpha/../beta", cwd).unwrap(),
            PathBuf::from("/home/me/project/beta")
        );
        assert_eq!(
            destination_path("./alpha", cwd).unwrap(),
            PathBuf::from("/home/me/project/alpha")
        );
        assert_eq!(
            destination_path("/tmp/a/../b", cwd).unwrap(),
            PathBuf::from("/tmp/b")
        );
        assert_eq!(normalize_path(Path::new("/../..")), PathBuf::from("/"));
    }

    #[test]
    fn a_batch_failure_with_nothing_done_keeps_the_single_error() {
        assert_eq!(
            batch_failure(
                0,
                5,
                "Moved",
                " to Trash",
                "Couldn’t move “x” to the Trash: nope".into()
            ),
            "Couldn’t move “x” to the Trash: nope"
        );
        assert_eq!(
            batch_failure(0, 1, "Deleted", "", "Couldn’t delete “x”: nope".into()),
            "Couldn’t delete “x”: nope"
        );
    }

    #[test]
    fn a_partial_batch_failure_names_how_many_finished() {
        assert_eq!(
            batch_failure(
                2,
                5,
                "Moved",
                " to Trash",
                "Couldn’t move “x” to the Trash: nope".into()
            ),
            "Moved 2 of 5 to Trash; 1 failed: Couldn’t move “x” to the Trash: nope"
        );
        assert_eq!(
            batch_failure(1, 2, "Deleted", "", "Couldn’t delete “y”: nope".into()),
            "Deleted 1 of 2; 1 failed: Couldn’t delete “y”: nope"
        );
        assert_eq!(
            batch_failure(1, 3, "Moved", "", "Couldn’t move “y”: nope".into()),
            "Moved 1 of 3; 1 failed: Couldn’t move “y”: nope"
        );
        assert_eq!(
            batch_failure(1, 3, "Copied", "", "Couldn’t copy “y”: nope".into()),
            "Copied 1 of 3; 1 failed: Couldn’t copy “y”: nope"
        );
        assert_eq!(
            batch_failure(1, 3, "Renamed", "", "Couldn’t rename “y”: nope".into()),
            "Renamed 1 of 3; 1 failed: Couldn’t rename “y”: nope"
        );
        assert_eq!(
            batch_failure(1, 3, "Extracted", "", "Couldn’t write “y”: nope".into()),
            "Extracted 1 of 3; 1 failed: Couldn’t write “y”: nope"
        );
    }

    #[test]
    fn windows_only_name_rules_refuse_device_names_and_punctuation() {
        for name in [
            "CON", "con.txt", "Prn", "aux.md", "NUL", "COM1", "com9.txt", "LPT3",
        ] {
            assert!(
                windows_name_problem(name).is_some(),
                "{name:?} is a reserved device name on Windows"
            );
        }
        for name in [
            "notes.", "notes ", "a<b", "a>b", "a:b", "a\"b", "a|b", "a?b", "a*b",
        ] {
            assert!(
                windows_name_problem(name).is_some(),
                "{name:?} is not a name Windows keeps as typed"
            );
        }
        for name in ["notes.txt", "CONSOLE", "COM0", "company.txt", "lpt"] {
            assert!(
                windows_name_problem(name).is_none(),
                "{name:?} is an ordinary name on Windows"
            );
        }
    }
}
