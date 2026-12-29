use crate::app::App;
use crate::vfs as fs;
use rune::{TextEdit, Tx};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::*;

mod submit;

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
    // The names a many-item sheet lists, taken when the sheet opened: the first five
    // selected names and a count of the rest, already joined. A reload under the open
    // sheet does not rewrite them; they are the names the user confirmed.
    pub names: String,
    pub edit: TextEdit,
    pub error: Option<String>,
    // How many of `targets` a reload since the sheet opened has removed from the
    // listing (trash and delete sheets): the names snapshot stays as opened, the
    // sheet says so, and Confirm first refreshes to the remaining targets for
    // review instead of silently acting on the subset. Zero while the snapshot
    // still matches.
    pub missing: usize,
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

// The listed names for `names` remaining targets, in the sheet_names shape: the first
// five and a count of the rest, and nothing for a single item (its heading names it).
fn snapshot_names(names: &[String]) -> String {
    if names.len() <= 1 {
        return String::new();
    }
    let shown = &names[..names.len().min(5)];
    let mut text = shown.join("\n");
    if names.len() > shown.len() {
        text.push_str(&format!("\nand {} more", names.len() - shown.len()));
    }
    text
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
                names: String::new(),
                edit,
                error: None,
                missing: 0,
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
            names: String::new(),
            edit,
            error: None,
            missing: 0,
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
                names: String::new(),
                edit,
                error: None,
                missing: 0,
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
            names: String::new(),
            edit,
            error: None,
            missing: 0,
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
        let names = self.sheet_names(&targets);
        self.sheet = Some(Sheet {
            kind,
            targets,
            name,
            names,
            edit: TextEdit::new(""),
            error: None,
            missing: 0,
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
            names: String::new(),
            edit,
            error: None,
            missing: 0,
        });
    }

    fn sheet_name(&self, targets: &[String]) -> Option<String> {
        match targets {
            [] => None,
            [id] => self.entry_name(id).map(str::to_owned),
            many => Some(format!("{} items", many.len())),
        }
    }

    // The names a many-item sheet lists, taken from the selection the sheet's targets
    // were just snapshotted from: one walk of the shown rows, here at open time, instead
    // of a listing scan per target on every paint. A single target lists no names.
    fn sheet_names(&self, targets: &[String]) -> String {
        if targets.len() > 1 {
            self.listing.selected_names_snapshot()
        } else {
            String::new()
        }
    }

    // Recomputes how many targets an open trash/delete sheet has lost to a reload, so
    // the sheet can say the opening snapshot is out of date before Confirm is pressed.
    // One set built from the current rows per landing read, never per paint: painting
    // stays the snapshot clone that made the sheet cheap. Confirm re-checks anyway.
    pub(super) fn refresh_sheet_missing(&mut self) {
        let missing = match &self.sheet {
            Some(sheet) if matches!(sheet.kind, SheetKind::Trash | SheetKind::Delete) => {
                let present: HashSet<&str> = self
                    .listing
                    .rows()
                    .iter()
                    .map(|entry| entry.id.as_str())
                    .collect();
                sheet
                    .targets
                    .iter()
                    .filter(|id| !present.contains(id.as_str()))
                    .count()
            }
            _ => return,
        };
        if let Some(sheet) = &mut self.sheet {
            sheet.missing = missing;
        }
    }

    // A trash/delete Confirm whose targets a reload has since removed must not act
    // silently on the subset that remains: narrow the sheet to those still here,
    // refresh its heading and names to them, and make the user confirm the refreshed
    // sheet. An unchanged batch returns `None` and proceeds on the fast path; a batch
    // with nothing left also returns `None`, so the submit handlers keep reporting
    // every target gone. Resolution mirrors `entry_snapshot` (the listing's rows),
    // built as one map here instead of a scan per target.
    fn review_missing_targets(&mut self, sheet: &mut Sheet) -> Option<String> {
        if !matches!(sheet.kind, SheetKind::Trash | SheetKind::Delete) {
            return None;
        }
        let names_by_id: HashMap<&str, &str> = self
            .listing
            .rows()
            .iter()
            .map(|entry| (entry.id.as_str(), entry.name.as_str()))
            .collect();
        let mut remaining: Vec<String> = Vec::new();
        let mut remaining_names: Vec<String> = Vec::new();
        for id in &sheet.targets {
            if let Some(name) = names_by_id.get(id.as_str()) {
                remaining.push(id.clone());
                remaining_names.push((*name).to_owned());
            }
        }
        let missing = sheet.targets.len() - remaining.len();
        if missing == 0 {
            sheet.missing = 0;
            return None;
        }
        if remaining.is_empty() {
            sheet.missing = missing;
            return None;
        }
        sheet.name = if remaining.len() == 1 {
            remaining_names[0].clone()
        } else {
            format!("{} items", remaining.len())
        };
        sheet.names = snapshot_names(&remaining_names);
        sheet.targets = remaining;
        sheet.missing = 0;
        let gone = if missing == 1 {
            "1 item is".to_owned()
        } else {
            format!("{missing} items are")
        };
        let left = if sheet.targets.len() == 1 {
            "item"
        } else {
            "items"
        };
        Some(format!(
            "{gone} no longer in this folder and won’t be removed. \
             Review the remaining {left}, then confirm again."
        ))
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
        let Some(mut sheet) = self.sheet.take() else {
            return;
        };
        if let Some(message) = self.review_missing_targets(&mut sheet) {
            sheet.error = Some(message);
            sheet.edit.focused = sheet.kind != SheetKind::Trash;
            self.sheet = Some(sheet);
            return;
        }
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
