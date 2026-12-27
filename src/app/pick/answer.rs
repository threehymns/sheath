//! What the picker's buttons answer: the paths Accept prints, the one question a Save asks
//! before it answers, and the status the process leaves with.

use super::{CANCELLED, CHOSE, FAILED, Mode, STATUS};
use crate::app::App;
use rune::Tx;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

impl App {
    /// Accepts the picker's choice. A folder the field names, or one focused in `open` mode, is
    /// stepped into the way a double click opens it, since a file dialog cannot return one.
    pub(super) fn pick_accept(&mut self, tx: &mut Tx) {
        // A sheet's Return picks its row, so it never ends the dialog.
        if self
            .pick
            .as_ref()
            .is_some_and(|pick| pick.menu || pick.choice_menu.is_some())
        {
            return;
        }
        // A double click answers the file it hit, whatever the field held before the press.
        if let Some(path) = self.pick.as_mut().and_then(|pick| pick.accept.take()) {
            self.finish_pick(&[path], CHOSE, tx);
            return;
        }
        let paths = self.pick_answer();
        if paths.is_empty() {
            if let Some(path) = self.pick_folder_to_enter() {
                self.navigate(path);
                // The name that named the folder is spent: inside the folder it opened it
                // resolves to nothing, so the field goes back to mirroring the rows there.
                self.reset_pick_name();
            }
            return;
        }
        // A Save over a file that is already there asks once: the first Accept only names the
        // file, and the next one answers with the path.
        if let Some(path) = self.save_confirmation(&paths) {
            if let Some(pick) = &mut self.pick {
                pick.confirm = Some(path);
                // The question takes the room over the footer; a panel still floating there
                // would cover it, and the field's Return is what asked it.
                pick.stop_suggesting();
            }
            return;
        }
        self.finish_pick(&paths, CHOSE, tx);
    }

    /// A folder the dialog made: the picker's next place or its answer. A Save steps into it so
    /// the file being named lands inside it; Open and Folder hand the folder to the field, where
    /// it is the typed answer at once, before the rescan that selects it lands. False when no
    /// picker made it, so the browser keeps its own behavior.
    pub(crate) fn pick_created_folder(&mut self, path: PathBuf, name: &str, tx: &mut Tx) -> bool {
        let Some(pick) = &self.pick else {
            return false;
        };
        if pick.mode == Mode::Save {
            self.navigate(path);
        } else {
            // The rows behind the field still answer until the new read lands; the made folder
            // is the answer now, so the old selection and the old mirror both go.
            self.clear_selection();
            if let Some(pick) = &mut self.pick {
                pick.name_bytes = None;
                pick.confirm = None;
                pick.show_name(name.to_owned());
                pick.typed = true;
                pick.name.focused = true;
            }
            self.pending_select = Some((vec![crate::app::entry::row_id(None, name)], true));
            self.reload();
        }
        if let Some(pick) = &mut self.pick {
            pick.name.focused = true;
        }
        tx.focus("pick-name", true);
        true
    }

    /// The file a Save's last Accept asked about, while `answer` still names it. The field can
    /// be edited or a row chosen after the question, and that is another answer: the file it
    /// names has not been asked about. `pick_replacing` measures the answer itself; the footer
    /// has already measured it and passes the one it counted.
    pub fn pick_replacing_in(&self, answer: &[PathBuf]) -> Option<&Path> {
        let pick = self.pick.as_ref()?;
        let asked = pick.confirm.as_deref()?;
        answer.iter().any(|path| path == asked).then_some(asked)
    }

    /// The file a Save's last Accept asked about, while the answer still names it.
    pub fn pick_replacing(&self) -> Option<&Path> {
        self.pick_replacing_in(&self.pick_answer())
    }

    /// Forgets the replace question once the answer names something else, so coming back to the
    /// same name asks again rather than answering on the strength of the first question.
    pub(crate) fn forget_stale_pick_confirmation(&mut self) {
        if self.pick.as_ref().is_none_or(|pick| pick.confirm.is_none()) {
            return;
        }
        let answer = self.pick_answer();
        if let Some(pick) = &mut self.pick
            && pick
                .confirm
                .as_ref()
                .is_some_and(|asked| !answer.iter().any(|path| path == asked))
        {
            pick.confirm = None;
        }
    }

    /// The accept button's text: the question a Save is asking, the frontend's own verb, or the
    /// mode's, naming the count the footer already measured.
    pub fn pick_accept_label(&self, chosen: usize, replacing: bool) -> String {
        let Some(pick) = &self.pick else {
            return String::new();
        };
        if replacing {
            return "Replace".to_owned();
        }
        if let Some(label) = &pick.accept_label {
            return label.clone();
        }
        match (pick.mode, chosen) {
            (Mode::Open, many) if pick.multiple && many > 1 => format!("Open {many} Items"),
            (Mode::Folder, many) if pick.multiple && many > 1 => {
                format!("Select {many} Folders")
            }
            _ => pick.mode.accept_label().to_owned(),
        }
    }

    /// The path a Save would overwrite, when Accept has to ask before it answers it.
    pub(crate) fn save_confirmation(&self, paths: &[PathBuf]) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        let [path] = paths else {
            return None;
        };
        (pick.mode == Mode::Save
            && crate::vfs::is_file(path)
            && self.pick_replacing() != Some(path.as_path()))
        .then(|| path.clone())
    }

    /// Drops the typed name once the picker has stepped into the folder it named.
    fn reset_pick_name(&mut self) {
        if let Some(pick) = &mut self.pick {
            pick.typed = false;
            pick.name_bytes = None;
            pick.confirm = None;
            pick.show_name(String::new());
        }
    }

    /// Whether Accept has a folder to step into rather than an answer: an Open or a Save whose
    /// field names a folder, or whose focused row is one. The button enables on the rule Return
    /// follows, so the primary action is not dead while a folder is the obvious next place.
    /// A named folder comes from the memo's one stat, not a fresh one per frame.
    pub fn pick_would_enter(&self) -> bool {
        let Some(pick) = &self.pick else {
            return false;
        };
        if !matches!(pick.mode, Mode::Open | Mode::Save) {
            return false;
        }
        if !pick.name.text.trim().is_empty() {
            return self.pick_typed_is_dir();
        }
        self.selected_entry().is_some_and(|entry| entry.is_dir)
    }

    /// Whether Accept would step into a folder instead of answering with `answer`: only
    /// an empty answer steps anywhere, so a non-empty one costs no stat at all. The
    /// footer has already measured the answer and passes the one it counted.
    pub fn pick_would_enter_in(&self, answer: &[PathBuf]) -> bool {
        answer.is_empty() && self.pick_would_enter()
    }

    /// The folder an empty answer steps into: the one the field names, when the answer is empty
    /// because that name is a folder, otherwise the focused row.
    fn pick_folder_to_enter(&self) -> Option<PathBuf> {
        let pick = self.pick.as_ref()?;
        if !pick.name.text.trim().is_empty() {
            let stat = super::memo::typed_stat(&self.cwd, &pick.name.text);
            return stat.is_dir.then_some(stat.path);
        }
        // A folder picker already answers the folder it is in, so a file row is no way in. Open
        // and Save both enter a folder the keyboard moved to.
        if pick.mode == Mode::Folder {
            return None;
        }
        self.selected_entry()
            .filter(|entry| entry.is_dir)
            .map(|entry| entry.path.clone())
    }

    /// Closes a picker that chose nothing.
    pub(super) fn pick_cancel(&mut self, tx: &mut Tx) {
        if self.pick.is_some() {
            self.finish_pick(&[], CANCELLED, tx);
        }
    }

    fn finish_pick(&mut self, paths: &[PathBuf], status: i32, tx: &mut Tx) {
        let print0 = self.pick.as_ref().is_some_and(|pick| pick.print0);
        if print_paths(paths, print0).is_err() {
            STATUS.store(FAILED, Ordering::Relaxed);
        } else {
            // The filter and the choices are only part of a choice, and only the portal asks
            // for them: a missing report leaves them out of the answer, never the paths that
            // were printed. A report the picker could not write is no answer at all, though:
            // the portal asked for it, so the status says the request failed and the portal
            // fails the result rather than accepting the paths it already has.
            let wrote = if status == CHOSE
                && let Some(pick) = self.pick.as_ref()
                && let Some(path) = &pick.filter_out
            {
                std::fs::write(path, report(pick)).is_ok()
            } else {
                true
            };
            STATUS.store(if wrote { status } else { FAILED }, Ordering::Relaxed);
        }
        tx.close_window();
    }
}

/// The private report the portal reads back: the filter the dialog settled on, then one line
/// per choice with its id and the value it was left holding.
fn report(pick: &super::Pick) -> String {
    let mut report = format!("filter {}\n", pick.filter);
    for choice in &pick.choices {
        report.push_str(&format!(
            "choice {}\t{}\n",
            report_field(&choice.choice.id),
            report_field(&choice.value())
        ));
    }
    report
}

/// A choice id or value as one report field: alphanumerics and the characters a path may keep
/// as themselves, with everything else `%XX`-encoded, so no id or value splits the line.
fn report_field(text: &str) -> String {
    let mut field = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            field.push(byte as char);
        } else {
            field.push_str(&format!("%{byte:02X}"));
        }
    }
    field
}

/// Writes the chosen paths, one per line, or NUL-separated for a consumer that takes `--print0`.
#[cfg(not(target_arch = "wasm32"))]
fn print_paths(paths: &[PathBuf], print0: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for path in paths {
        out.write_all(path.as_os_str().as_encoded_bytes())?;
        out.write_all(if print0 { b"\0" } else { b"\n" })?;
    }
    out.flush()
}

#[cfg(target_arch = "wasm32")]
fn print_paths(_paths: &[PathBuf], _print0: bool) -> std::io::Result<()> {
    Ok(())
}
