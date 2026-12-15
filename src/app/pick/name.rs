//! What the footer's field holds and what Accept would answer: the names the rows mirror, the
//! path a typed name resolves to, and the exact paths the current answer is made of.

use super::memo::{
    DiskObs, normalize, normalize_via, record_disk, record_observe, record_parent, record_stat,
    typed_path_via, typed_stat,
};
use super::save_name;
use super::{Mode, Pick};
use crate::app::{App, Entry};
use std::path::{Path, PathBuf};

impl App {
    /// Whether a row passes the picker's filter. Folders always do, so a picker can be navigated.
    pub fn pick_matches(&self, entry: &Entry) -> bool {
        let Some(pick) = &self.pick else {
            return true;
        };
        if entry.is_dir {
            return true;
        }
        let Some(filter) = pick.filter() else {
            return true;
        };
        filter.matches_name(&entry.name)
    }

    /// The files a choice would return: selected, visible, and passing the filter.
    fn pick_selection(&self) -> Vec<PathBuf> {
        if !self.pick.as_ref().is_some_and(|pick| pick.multiple) {
            return self
                .selected_entry()
                .filter(|entry| !entry.is_dir && self.pick_matches(entry))
                .map(|entry| entry.path.clone())
                .into_iter()
                .collect();
        }
        // The rows are already in display order, so walking them once says which ones are
        // chosen without looking every chosen id up in the whole listing again.
        self.listing
            .selected_rows()
            .filter(|entry| !entry.is_dir && self.pick_matches(entry))
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The folders chosen in a `folder` request that accepts several: the selected rows that are
    /// folders, in the list's order.
    fn pick_folders(&self) -> Vec<PathBuf> {
        self.listing
            .selected_rows()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// The names the footer mirrors now, from the memo when the state it was computed
    /// for still stands.
    fn pick_mirror_name(&self) -> String {
        if let Some(memo) = self.pick_memo()
            && let Some(name) = memo.as_ref().and_then(|entry| entry.mirror_name.as_ref())
        {
            return name.clone();
        }
        let name = self.pick_mirror_name_fresh();
        if let Some(mut memo) = self.pick_memo()
            && let Some(entry) = memo.as_mut()
        {
            entry.mirror_name = Some(name.clone());
        }
        name
    }

    /// The names the footer mirrors: every name the choice would return, in the list's order
    /// and joined with commas, or the one row a click chose. Only `open` answers a set, so only
    /// there does the field ever hold a list.
    fn pick_mirror_name_fresh(&self) -> String {
        let Some(pick) = &self.pick else {
            return String::new();
        };
        // `open` lists the files it would answer with, and so does a `folder` request that
        // answers several folders; every other mode names the one row it chose.
        if pick.mode == Mode::Open || (pick.mode == Mode::Folder && pick.multiple) {
            let paths = if pick.mode == Mode::Folder {
                self.pick_folders()
            } else {
                self.pick_selection()
            };
            let names: Vec<String> = paths
                .iter()
                .filter_map(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            if !names.is_empty() {
                return names.join(", ");
            }
        }
        let ids = self.selected_ids();
        let [id] = ids.as_slice() else {
            return String::new();
        };
        let Some(entry) = self.listing.find(id) else {
            return String::new();
        };
        let fits = match pick.mode {
            Mode::Open => true,
            Mode::Save => !entry.is_dir,
            Mode::Folder => entry.is_dir,
        };
        if fits {
            entry.name.clone()
        } else {
            String::new()
        }
    }

    /// Shows the names of the rows chosen in the footer's field, the way the desktop dialogs do,
    /// and stops the moment the field is the user's: from the first keystroke it is theirs, and
    /// a name that happens to spell the mirror again is still the path they typed.
    pub(crate) fn sync_pick_name(&mut self) -> bool {
        // The typed gate stands above the mirror: a typed field costs none of it.
        if self.pick.as_ref().is_some_and(|pick| pick.typed_now()) {
            let Some(pick) = &mut self.pick else {
                return false;
            };
            pick.typed = true;
            // The request's exact bytes stood for the name as it was given. Text the field now
            // reads differently is the name it spells, so the bytes stop applying and an edit
            // resolves as the text that was typed.
            if pick.name.text != pick.mirror {
                pick.name_bytes = None;
            }
            return false;
        }
        if self.pick.is_none() {
            return false;
        }
        // Untyped, the field spells the mirror: a memo holding that mirror is a hit.
        if let Some(memo) = self.pick_memo()
            && let Some(entry) = memo.as_ref()
            && let Some(name) = &entry.mirror_name
            && self
                .pick
                .as_ref()
                .is_some_and(|pick| pick.name.text == *name)
        {
            return false;
        }
        let name = self.pick_mirror_name();
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if pick.name.text == name {
            pick.mirror = name;
            return false;
        }
        pick.show_name(name);
        true
    }

    /// Whether a path the field names passes the filter. The dropdown's globs apply to a name
    /// typed as much as to a row clicked, so a faint file cannot be smuggled in by spelling it.
    fn pick_typed_matches(&self, path: &Path) -> bool {
        let Some(pick) = &self.pick else {
            return true;
        };
        let Some(filter) = pick.filter() else {
            return true;
        };
        if filter.globs.is_empty() {
            return true;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        filter.matches_name(&name)
    }

    /// The paths an accept would print right now, from the memo when its state still
    /// stands, disk included. The footer's count and disabled state read this.
    pub fn pick_answer(&self) -> Vec<PathBuf> {
        if self.pick.is_none() {
            return Vec::new();
        }
        if let Some(memo) = self.pick_memo()
            && let Some(answer) = memo.as_ref().and_then(|entry| entry.answer.as_ref())
        {
            return answer.clone();
        }
        let mut disk = Vec::new();
        let answer = self.pick_answer_fresh(&mut disk);
        #[cfg(test)]
        super::memo::run_after_compute_hook();
        if let Some(mut memo) = self.pick_memo()
            && let Some(entry) = memo.as_mut()
        {
            entry.answer = Some(answer.clone());
            for obs in disk {
                record_disk(&mut entry.disk, obs);
            }
        }
        answer
    }

    /// Computed afresh; every disk reading is recorded in `disk` as made, so
    /// the memo stores the observations behind the answer, not a later re-read.
    fn pick_answer_fresh(&self, disk: &mut Vec<DiskObs>) -> Vec<PathBuf> {
        let Some(pick) = &self.pick else {
            return Vec::new();
        };
        match pick.mode {
            Mode::Open => self.pick_open_answer(pick, disk),
            Mode::Save => self.pick_save_answer(pick, disk),
            Mode::Folder => self.pick_folder_answer(pick, disk),
        }
    }

    /// An open answers the name or path typed in the field, or else the rows chosen.
    fn pick_open_answer(&self, pick: &Pick, disk: &mut Vec<DiskObs>) -> Vec<PathBuf> {
        if pick.typed_now() {
            // Only spaces name nothing here; any other text is the path itself, spaces
            // and all, because a folder's name may begin or end with one.
            if pick.name.text.trim().is_empty() {
                return Vec::new();
            }
            let stat = typed_stat(&self.cwd, &pick.name.text);
            record_stat(disk, &stat);
            return if stat.is_file && self.pick_typed_matches(&stat.path) {
                vec![stat.path]
            } else {
                Vec::new()
            };
        }
        self.pick_selection()
    }

    /// A folder answers the folders chosen while the field is still theirs, the folder the field
    /// names, or the one on screen when neither says anything.
    fn pick_folder_answer(&self, pick: &Pick, disk: &mut Vec<DiskObs>) -> Vec<PathBuf> {
        if !pick.typed_now() {
            let folders = if pick.multiple {
                self.pick_folders()
            } else {
                // The row's own path, not the text: a name with spaces around it, or bytes that
                // are not UTF-8, does not survive a trip through the field.
                self.selected_entry()
                    .filter(|entry| entry.is_dir)
                    .map(|entry| vec![entry.path.clone()])
                    .unwrap_or_default()
            };
            if !folders.is_empty() {
                return folders;
            }
        }
        if pick.name.text.trim().is_empty() {
            return vec![self.cwd.clone()];
        }
        let stat = typed_stat(&self.cwd, &pick.name.text);
        record_stat(disk, &stat);
        if stat.is_dir {
            vec![stat.path]
        } else {
            vec![self.cwd.clone()]
        }
    }

    /// A save answers the request's own name by its bytes, the row it mirrors by its own path,
    /// or else the path the field names.
    fn pick_save_answer(&self, pick: &Pick, disk: &mut Vec<DiskObs>) -> Vec<PathBuf> {
        let typed = pick.typed_now();
        // The name the request carried, still in the field: it names the file by its own bytes,
        // which a UTF-8 field could only show as a replacement. No filter extension is added:
        // the request is naming the file it already has.
        if typed
            && pick.name.text == pick.mirror
            && let Some(name) = &pick.name_bytes
        {
            let pre = if name.is_absolute() {
                name.clone()
            } else {
                self.cwd.join(name)
            };
            let via = normalize_via(&pre);
            let path = normalize(pre);
            let folder = path.parent().is_some_and(|p| record_parent(disk, p));
            let is_dir = record_observe(disk, &path, via);
            return if folder && !is_dir {
                vec![path]
            } else {
                Vec::new()
            };
        }
        // The field still naming the row a click chose is that row's own path, wherever its
        // folder lies: a name found by a search is no name in the folder on screen.
        if !typed
            && !pick.mirror.is_empty()
            && let Some(entry) = self.selected_entry()
            && !entry.is_dir
            && entry.name == pick.mirror
        {
            return vec![entry.path.clone()];
        }
        // One stat of the named path settles the next two questions, and the last
        // too when the filter adds no extension.
        let mut named =
            (!pick.name.text.trim().is_empty()).then(|| typed_stat(&self.cwd, &pick.name.text));
        if let Some(stat) = &named {
            record_stat(disk, stat);
        }
        // A folder the field names is entered, not saved over: an extension a filter would add
        // must not turn `alpha` into `alpha.pdf` before the folder is seen.
        if named.as_ref().is_some_and(|stat| stat.is_dir) {
            return Vec::new();
        }
        // A name typed in full that is a file already there is that file, whatever extension a
        // filter adds to a new name: completing `Makefile` must not answer `Makefile.pdf`.
        if typed
            && let Some(stat) = &named
            && stat.is_file
        {
            return vec![stat.path.clone()];
        }
        let name = save_name(&pick.name.text, pick.filter());
        if name.is_empty() {
            return Vec::new();
        }
        let stat = match (name == pick.name.text, named.take()) {
            (true, Some(stat)) => stat,
            _ => {
                let stat = typed_stat(&self.cwd, &name);
                record_stat(disk, &stat);
                stat
            }
        };
        // A Save names a file in a folder that is already there. A path below a folder that is
        // not there is one the program that asked could never create.
        let folder = stat.path.parent().is_some_and(|p| record_parent(disk, p));
        if folder && !stat.is_dir {
            vec![stat.path]
        } else {
            Vec::new()
        }
    }

    /// A row click hands the footer's field back to the selection: the selection is the answer
    /// again, and a path typed before the click is spent.
    pub(crate) fn pick_adopt_selection(&mut self) {
        let name = self.pick_mirror_name();
        let Some(pick) = self.pick.as_ref() else {
            return;
        };
        // A `save` click on a folder, or a `folder` click on a file, has no name this mode could
        // put in the field, so the field keeps the text it held. `open` takes any row's name,
        // folder or not: Enter on it steps into the folder.
        if pick.mode != Mode::Open && name.is_empty() {
            return;
        }
        if let Some(pick) = &mut self.pick {
            pick.typed = false;
            pick.name_bytes = None;
            pick.accept = None;
            // The field is the rows' again, so it holds their name even when it held the name
            // of a row before: the click is an answer, not a suggestion to keep.
            pick.show_name(name);
        }
    }
}

/// The path a typed field names: `~` expanded, a relative name joined to the folder on screen,
/// and `.`/`..` resolved before it is looked up or answered. A dialog that walked into `..` would
/// show its own steps in the path bar, and a caller would receive a path that walks them.
pub(super) fn typed_path(cwd: &Path, text: &str) -> PathBuf {
    typed_path_via(cwd, text).0
}

#[cfg(test)]
mod tests {
    use super::typed_path;

    #[cfg(unix)]
    #[test]
    fn a_parent_step_out_of_a_link_keeps_the_folder_the_link_names() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere").join("target");
        std::fs::create_dir_all(target.join("inner")).unwrap();
        std::fs::create_dir(dir.path().join("here")).unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join("here").join("link")).unwrap();
        let elsewhere = std::fs::canonicalize(dir.path().join("elsewhere")).unwrap();
        assert_eq!(
            typed_path(dir.path(), "here/link/../new.txt"),
            elsewhere.join("new.txt"),
            "`..` walks out of the folder the link points at, not the one holding it"
        );
    }

    #[test]
    fn a_name_that_is_not_there_still_walks_its_dots() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            typed_path(dir.path(), "gone/../new.txt"),
            dir.path().join("new.txt"),
            "a step through a folder that does not exist is still lexical"
        );
        assert_eq!(
            typed_path(dir.path(), "./new.txt"),
            dir.path().join("new.txt"),
            "a leading `.` is the folder on screen"
        );
    }
}
