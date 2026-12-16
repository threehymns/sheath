//! What the footer's field holds and what Accept would answer: the names the rows mirror, the
//! path a typed name resolves to, and the exact paths the current answer is made of.

use super::cli::expand;
use super::save_name;
use super::{Mode, Pick};
use crate::app::{App, Entry};
use std::path::{Component, Path, PathBuf};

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

    /// The names the footer mirrors: every name the choice would return, in the list's order
    /// and joined with commas, or the one row a click chose. Only `open` answers a set, so only
    /// there does the field ever hold a list.
    fn pick_mirror_name(&self) -> String {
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
        let name = self.pick_mirror_name();
        let Some(pick) = &mut self.pick else {
            return false;
        };
        // The same rule the answer uses: text the footer wrote is pristine and still spells the
        // mirror, while a typed field is the user's from the first keystroke on.
        if pick.typed_now() {
            pick.typed = true;
            // The request's exact bytes stood for the name as it was given. Text the field now
            // reads differently is the name it spells, so the bytes stop applying and an edit
            // resolves as the text that was typed.
            if pick.name.text != pick.mirror {
                pick.name_bytes = None;
            }
            return false;
        }
        if pick.name.text == name {
            pick.mirror = name;
            return false;
        }
        pick.show_name(name);
        true
    }

    /// The path the footer's field names, resolved against the folder on screen. `~` expands as
    /// it does elsewhere in the app, and a bare name is looked for here first.
    pub(super) fn pick_typed(&self) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        // Only spaces name nothing here; any other text is the path itself, spaces and all,
        // because a folder's name may begin or end with one.
        if pick.name.text.trim().is_empty() {
            return None;
        }
        let path = typed_path(&self.cwd, &pick.name.text);
        crate::vfs::exists(&path).then_some(path)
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

    /// The paths an accept would print right now. The footer's count and its disabled state read
    /// this, so the button can neither promise a choice nor accept one the answer does not hold.
    pub fn pick_answer(&self) -> Vec<PathBuf> {
        let Some(pick) = &self.pick else {
            return Vec::new();
        };
        match pick.mode {
            Mode::Open => self.pick_open_answer(pick),
            Mode::Save => self.pick_save_answer(pick),
            Mode::Folder => self.pick_folder_answer(pick),
        }
    }

    /// An open answers the name or path typed in the field, or else the rows chosen.
    fn pick_open_answer(&self, pick: &Pick) -> Vec<PathBuf> {
        if pick.typed_now() {
            return self
                .pick_typed()
                .filter(|path| crate::vfs::is_file(path))
                .filter(|path| self.pick_typed_matches(path))
                .map(|path| vec![path])
                .unwrap_or_default();
        }
        self.pick_selection()
    }

    /// A folder answers the folders chosen while the field is still theirs, the folder the field
    /// names, or the one on screen when neither says anything.
    fn pick_folder_answer(&self, pick: &Pick) -> Vec<PathBuf> {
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
        self.pick_typed()
            .filter(|path| crate::vfs::is_dir(path))
            .map(|path| vec![path])
            .unwrap_or_else(|| vec![self.cwd.clone()])
    }

    /// A save answers the request's own name by its bytes, the row it mirrors by its own path,
    /// or else the path the field names.
    fn pick_save_answer(&self, pick: &Pick) -> Vec<PathBuf> {
        let typed = pick.typed_now();
        // The name the request carried, still in the field: it names the file by its own bytes,
        // which a UTF-8 field could only show as a replacement. No filter extension is added:
        // the request is naming the file it already has.
        if typed
            && pick.name.text == pick.mirror
            && let Some(name) = &pick.name_bytes
        {
            let path = if name.is_absolute() {
                name.clone()
            } else {
                self.cwd.join(name)
            };
            let path = normalize(path);
            let folder = path.parent().is_some_and(crate::vfs::is_dir);
            return if folder && !crate::vfs::is_dir(&path) {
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
        // A folder the field names is entered, not saved over: an extension a filter would add
        // must not turn `alpha` into `alpha.pdf` before the folder is seen.
        let path = typed_path(&self.cwd, &pick.name.text);
        if !pick.name.text.trim().is_empty() && crate::vfs::is_dir(&path) {
            return Vec::new();
        }
        // A name typed in full that is a file already there is that file, whatever extension a
        // filter adds to a new name: completing `Makefile` must not answer `Makefile.pdf`.
        if typed && crate::vfs::is_file(&path) {
            return vec![path];
        }
        let name = save_name(&pick.name.text, pick.filter());
        if name.is_empty() {
            return Vec::new();
        }
        let path = typed_path(&self.cwd, &name);
        // A Save names a file in a folder that is already there. A path below a folder that is
        // not there is one the program that asked could never create.
        let folder = path.parent().is_some_and(crate::vfs::is_dir);
        if folder && !crate::vfs::is_dir(&path) {
            vec![path]
        } else {
            Vec::new()
        }
    }

    /// Whether the footer's field holds the user's typed text right now. The marquee sweep
    /// asks it before keeping its unchanged-sweep fast path: a keystroke typed behind a held
    /// pointer leaves the swept rows and both versions untouched, so only this check stops
    /// the sweep from mistaking the typed name for the rows it already applied. Untouched,
    /// it is the picker's own typed check alone -- no rebuild, no filesystem look.
    pub(crate) fn pick_field_is_typed(&self) -> bool {
        self.pick.as_ref().is_some_and(|pick| pick.typed_now())
    }

    /// A row click hands the footer's field back to the selection: the selection is the answer
    /// again, and a path typed before the click is spent.
    pub(crate) fn pick_adopt_selection(&mut self) {
        self.adopt_pick_selection(false);
    }

    /// A box sweep hands the field back to the swept rows even when this mode has no name
    /// for them: a held sweep is choosing rows continuously, so text typed behind the held
    /// pointer must not outlive it and answer instead of the rows on screen. Clearing the
    /// typed state on an empty mirror leaves Accept answering from the swept rows alone
    /// (nothing in `save`, the folder on screen in `folder`), where a click on a folder in
    /// `save` keeps the name it had because the click chose no answer.
    pub(crate) fn pick_adopt_swept_selection(&mut self) {
        self.adopt_pick_selection(true);
    }

    fn adopt_pick_selection(&mut self, clear_empty_mirror: bool) {
        let name = self.pick_mirror_name();
        let Some(pick) = self.pick.as_ref() else {
            return;
        };
        // A `save` click on a folder, or a `folder` click on a file, has no name this mode could
        // put in the field, so the field keeps the text it held. `open` takes any row's name,
        // folder or not: Enter on it steps into the folder. A sweep passes `clear_empty_mirror`
        // instead, for the reason on `pick_adopt_swept_selection`.
        if !clear_empty_mirror && pick.mode != Mode::Open && name.is_empty() {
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
    // A path the field names is answered as the place it really is: `here/link/../new` walks
    // out of the folder the link points at, not the folder that holds the link.
    let path = expand(text);
    let path = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    normalize(path)
}

/// Whether Win32 would read a name as a different one: only the verbatim form keeps a name
/// that ends in a dot or a space.
#[cfg(any(windows, test))]
fn ends_in_dot_or_space(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes()
        .last()
        .is_some_and(|byte| *byte == b'.' || *byte == b' ')
}

/// The plain spelling of a verbatim UNC root. Server and share go into one path, because a
/// path that holds only the root separator would lose them to the root component that follows.
#[cfg(any(windows, test))]
fn unc_root(server: &std::ffi::OsStr, share: &std::ffi::OsStr) -> std::ffi::OsString {
    let mut root = std::ffi::OsString::from("\\\\");
    root.push(server);
    root.push("\\");
    root.push(share);
    root
}

/// A resolved path as the picker shows it. `canonicalize` answers a verbatim `\\?\…` path on
/// Windows, while the dialog and its caller both want the ordinary spelling. A name that ends
/// in a dot or a space keeps the verbatim form, because plain Win32 would read it as another
/// name.
#[cfg(not(target_arch = "wasm32"))]
fn plain_path(path: PathBuf) -> PathBuf {
    #[cfg(not(windows))]
    {
        path
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};

        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return path;
        };
        let kind = prefix.kind();
        let unnamed = match &kind {
            Prefix::VerbatimUNC(server, share) => {
                ends_in_dot_or_space(server) || ends_in_dot_or_space(share)
            }
            _ => false,
        };
        if unnamed
            || components
                .clone()
                .any(|part| ends_in_dot_or_space(part.as_os_str()))
        {
            return path;
        }
        let mut plain = PathBuf::new();
        match kind {
            Prefix::VerbatimDisk(disk) => plain.push(format!("{}:", disk as char)),
            Prefix::VerbatimUNC(server, share) => plain.push(unc_root(server, share)),
            _ => return path,
        }
        for component in components {
            plain.push(component.as_os_str());
        }
        plain
    }
}

/// A path with its `.` and `..` steps resolved. A `..` out of a link names the folder the link
/// points at, not the folder that holds it, so that one step is resolved through the filesystem;
/// every other step is lexical, so a name that is not there yet still resolves as the path it
/// spells.
fn normalize(path: PathBuf) -> PathBuf {
    let absolute = path.is_absolute();
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // Resolve the step through the filesystem when the component walked out of is a
                // link. A name that is not there yet, or a plain folder, pops lexically, which
                // keeps ordinary `.` and `..` navigation working for a path that does not
                // exist. The browser build has no links in its demo tree, so it stays lexical.
                #[cfg(not(target_arch = "wasm32"))]
                if let Ok(meta) = crate::vfs::symlink_metadata(&out)
                    && meta.file_type().is_symlink()
                    && let Ok(target) = crate::vfs::canonicalize(&out)
                {
                    out = plain_path(target);
                }
                let popped = out.pop();
                if !popped && !absolute {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ends_in_dot_or_space, typed_path, unc_root};

    #[test]
    fn a_name_that_ends_in_a_dot_or_a_space_needs_the_verbatim_form() {
        use std::ffi::OsStr;

        assert!(ends_in_dot_or_space(OsStr::new("name.")));
        assert!(ends_in_dot_or_space(OsStr::new("name ")));
        assert!(!ends_in_dot_or_space(OsStr::new("name")));
        assert!(!ends_in_dot_or_space(OsStr::new("")));
    }

    #[test]
    fn a_verbatim_unc_root_loses_only_its_verbatim_prefix() {
        use std::ffi::OsStr;

        assert_eq!(
            unc_root(OsStr::new("server"), OsStr::new("share")),
            OsStr::new("\\\\server\\share")
        );
    }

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
