mod disk;

use crate::vfs as fs;
use disk::{Readback, Stamp, stamp_of, text_hash};
use kdl::KdlDocument;
#[cfg(not(target_arch = "wasm32"))]
use notify::Watcher;
use rune::{Latest, Waker};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The config folder's watcher. A browser tab has no folder to watch, so the store reads its
/// defaults once and never wakes for a change.
#[cfg(not(target_arch = "wasm32"))]
type WatchHandle = notify::RecommendedWatcher;
#[cfg(target_arch = "wasm32")]
type WatchHandle = ();
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
use std::sync::mpsc::{Receiver, TryRecvError};

pub const CONFIG: &str = "config.kdl";

pub const KEYBINDS: &str = "keybinds.kdl";

/// An environment variable naming a folder, treating an empty value as unset the way the
/// XDG base directory spec does: `SHEATH_CONFIG_DIR=` must not write config.kdl into the
/// current folder.
#[cfg(not(target_arch = "wasm32"))]
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub fn dir() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        // A browser tab's config lives in OPFS, read and written through the in-memory tree.
        Some(crate::vfs::config_dir())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(dir) = env_dir("SHEATH_CONFIG_DIR") {
            return Some(dir);
        }
        #[cfg(target_os = "macos")]
        {
            env_dir("HOME").map(|home| home.join("Library/Application Support/Sheath"))
        }
        #[cfg(target_os = "windows")]
        {
            env_dir("APPDATA").map(|dir| dir.join("Sheath"))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            env_dir("XDG_CONFIG_HOME")
                .filter(|path| path.is_absolute())
                .or_else(|| env_dir("HOME").map(|home| home.join(".config")))
                .map(|dir| dir.join("sheath"))
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            None
        }
    }
}

pub fn state_dir() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(crate::vfs::state_dir())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(dir) = env_dir("SHEATH_STATE_DIR") {
            return Some(dir);
        }
        #[cfg(target_os = "macos")]
        {
            env_dir("HOME").map(|home| home.join("Library/Application Support/Sheath/State"))
        }
        #[cfg(target_os = "windows")]
        {
            env_dir("LOCALAPPDATA").map(|dir| dir.join("Sheath"))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            env_dir("XDG_STATE_HOME")
                .filter(|path| path.is_absolute())
                .or_else(|| env_dir("HOME").map(|home| home.join(".local/state")))
                .map(|dir| dir.join("sheath"))
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            None
        }
    }
}

/// Counts atomic writes in this process, so each temporary name is unique to its write:
/// two writers (this process's own overlapping saves, or a second Sheath window) must never
/// share one temp file and rename each other's half-written text into place.
static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Writes a sibling temporary file, then renames it, so a failed write leaves the old file whole.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let Some(dir) = path.parent() else {
        return Err(format!("{} has no folder", path.display()));
    };
    fs::create_dir_all(dir).map_err(|err| format!("Couldn’t make {}: {err}", dir.display()))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_owned());
    let count = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = dir.join(format!(".{name}.{}.{count}.tmp", std::process::id()));
    if let Err(err) = fs::write(&temp, text) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Couldn’t write {}: {err}", temp.display()));
    }
    fs::rename(&temp, path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("Couldn’t replace {}: {err}", path.display())
    })
}

/// A machine-owned file in the state directory: where it is, and the last problem reading or
/// writing it. Losing a state file is never fatal, so a missing one reads as `None` and the
/// caller's default stands in.
pub struct State {
    path: Option<PathBuf>,
    error: Option<String>,
    // A state with no file to miss (an app opened without one) saves silently; the default
    // and loaded states report the missing state folder.
    report_missing: bool,
}

impl Default for State {
    fn default() -> State {
        State {
            path: None,
            error: None,
            report_missing: true,
        }
    }
}

impl State {
    pub fn load(name: &str) -> State {
        State {
            path: state_dir().map(|dir| dir.join(name)),
            error: None,
            report_missing: true,
        }
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> State {
        State {
            path: Some(path),
            error: None,
            report_missing: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn none() -> State {
        State {
            path: None,
            error: None,
            report_missing: false,
        }
    }

    /// The file's text. A missing file is not a problem; a read that fails for another reason is
    /// kept for the caller to report.
    pub fn read(&mut self) -> Option<String> {
        let path = self.path.as_ref()?;
        match crate::vfs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                self.error = Some(format!("Couldn’t read {}: {err}", path.display()));
                None
            }
        }
    }

    pub fn write(&mut self, text: &str) {
        let Some(path) = self.path.clone() else {
            self.error = self
                .report_missing
                .then(|| "Couldn’t find a folder to save state in.".to_owned());
            return;
        };
        self.error = write_atomic(&path, text).err();
    }

    /// Records a problem the caller found in the file's text, naming the file.
    pub fn fail(&mut self, problem: &str) {
        self.error = Some(match &self.path {
            Some(path) => format!("Couldn’t read {}: {problem}", path.display()),
            None => problem.to_owned(),
        });
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub detail: String,
    pub report: String,
    read: bool,
}

fn schema(name: &str) -> &'static str {
    match name {
        CONFIG => {
            "top-level nodes: `settings { show-hidden inspector grid zebra-stripes folders-first confirm-trash confirm-delete show-kind show-size show-modified show-thumbnails system-icons }`,\n\
             `folder-rule \"name\" { match path=\"~/x/**\" layout grid sort name direction descending }`,\n\
             and `entry-rule \"name\" { match path=\"~/x/y\" hidden #true }`.\n\
             A rule takes `match` and `exclude` directives plus the properties its kind allows,\n\
             and every property also takes `inherit`."
        }
        KEYBINDS => {
            "one `keybinds { <command> \"<chord>\" }` node. A chord is one or more of ctrl,\n\
             alt, shift and super then a key name, and an empty string clears the shortcut."
        }
        _ => "",
    }
}

pub fn schema_problem(name: &str, path: Option<&Path>, error: &str) -> String {
    let mut report = format!("{name} has a rule it cannot read.\n\n  error: {error}\n");
    if let Some(path) = path {
        report.push_str(&format!("  file:  {}\n", path.display()));
    }
    report.push_str(&format!("\nwhat this file holds:\n  {}\n", schema(name)));
    report
}

fn syntax_problem(name: &str, path: &Path, err: &kdl::KdlError) -> Problem {
    let Some(diagnostic) = err.diagnostics.first() else {
        return Problem {
            detail: format!("{name} does not parse"),
            report: format!(
                "{name} does not parse.\n\n  file: {}\n\nwhat this file holds:\n  {}\n",
                path.display(),
                schema(name)
            ),
            read: false,
        };
    };
    let (line, column) = line_column(diagnostic.input.as_str(), diagnostic.span.offset());
    let message = diagnostic
        .message
        .clone()
        .or_else(|| diagnostic.label.clone())
        .unwrap_or_else(|| "the document does not parse".to_owned());
    let mut report = format!(
        "{name} does not parse.\n\n  file:  {}\n  place: line {line}, column {column}\n  error: {message}\n\n{}",
        path.display(),
        excerpt(
            diagnostic.input.as_str(),
            line,
            column,
            diagnostic.span.len()
        ),
    );
    if let Some(help) = &diagnostic.help {
        report.push_str(&format!("  help:  {help}\n"));
    }
    report.push_str(&format!("\nwhat this file holds:\n  {}\n", schema(name)));
    Problem {
        detail: format!("line {line}, column {column}: {message}"),
        report,
        read: false,
    }
}

fn read_problem(name: &str, path: &Path, err: &std::io::Error) -> Problem {
    Problem {
        detail: format!("Couldn’t read {name}: {err}"),
        report: format!(
            "{name} could not be read.\n\n  file:  {}\n  error: {err}\n",
            path.display()
        ),
        read: true,
    }
}

fn line_column(input: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (at, ch) in input.char_indices() {
        if at >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

fn excerpt(input: &str, line: usize, column: usize, length: usize) -> String {
    let lines: Vec<&str> = input.lines().collect();
    let mut out = String::new();
    for at in line.saturating_sub(1).max(1)..=(line + 1).min(lines.len()) {
        let Some(text) = lines.get(at - 1) else {
            continue;
        };
        out.push_str(&format!("  {at:>4} | {text}\n"));
        if at == line {
            let indent = column.saturating_sub(1);
            let start = text
                .char_indices()
                .nth(indent)
                .map(|(at, _)| at)
                .unwrap_or(text.len());
            let mut end = text.len().min(start.saturating_add(length.max(1)));
            while end < text.len() && !text.is_char_boundary(end) {
                end += 1;
            }
            let carets = text[start..end].chars().count().max(1);
            out.push_str(&format!(
                "       | {}{}\n",
                " ".repeat(indent),
                "^".repeat(carets)
            ));
        }
    }
    out
}

struct Loaded {
    doc: Option<KdlDocument>,
    problem: Option<Problem>,
    stamp: Option<Stamp>,
    /// The text `doc` was last read from or written as, kept so an edit that
    /// never reaches the disk can put the stored document back exactly as it
    /// was: `Store::edit` takes the document instead of cloning it, so the
    /// pristine text is the only untouched copy left. Set and cleared together
    /// with `doc` by every install and every successful edit.
    text: Option<String>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum WatchEvent {
    Changed,
    #[cfg(not(target_arch = "wasm32"))]
    Error(String),
}

pub struct Store {
    dir: Option<PathBuf>,
    files: BTreeMap<&'static str, Loaded>,
    changes: Option<Receiver<WatchEvent>>,
    _watcher: Option<WatchHandle>,
    /// Reads run on a worker, so `poll` never touches the disk; the newest request wins.
    reads: Latest<Vec<Readback>>,
    /// Counts writes, so a read that started before one can't put the text it replaced back.
    writes: u64,
    /// The `writes` count when the pending read was asked for.
    read_writes: u64,
    pub write_error: Option<String>,
}

/// Whether a watcher event is a read of a file, not a change to it.
///
/// Inotify reports the store's own opens and read-closes as access events; they must not
/// trigger the read that opens the files again. A close after a write is also an access
/// event (`IN_CLOSE_WRITE`), and a mapped overwrite can change a file with that event and
/// no modify event, so write-closes still count as a change.
#[cfg(not(target_arch = "wasm32"))]
fn read_access(kind: &notify::EventKind) -> bool {
    use notify::EventKind;
    use notify::event::{AccessKind, AccessMode};
    matches!(
        kind,
        EventKind::Access(AccessKind::Open(_))
            | EventKind::Access(AccessKind::Read)
            | EventKind::Access(AccessKind::Close(AccessMode::Read))
    )
}

/// Whether a watcher event reports a change to one of the store's files.
#[cfg(not(target_arch = "wasm32"))]
fn reports_change(event: &notify::Event) -> bool {
    !read_access(&event.kind)
        && event.paths.iter().any(|path| {
            path.file_name()
                .is_some_and(|name| name == CONFIG || name == KEYBINDS)
        })
}

impl Store {
    pub fn open() -> Store {
        match dir() {
            Some(dir) => Store::at(dir),
            None => Store::none(),
        }
    }

    pub fn none() -> Store {
        let mut files = BTreeMap::new();
        for name in [CONFIG, KEYBINDS] {
            files.insert(
                name,
                Loaded {
                    doc: None,
                    problem: None,
                    stamp: None,
                    text: None,
                },
            );
        }
        Store {
            dir: None,
            files,
            changes: None,
            _watcher: None,
            reads: Latest::default(),
            writes: 0,
            read_writes: 0,
            write_error: None,
        }
    }

    pub fn at(dir: PathBuf) -> Store {
        let mut store = Store::none();
        store.dir = Some(dir);
        for name in [CONFIG, KEYBINDS] {
            store.read(name);
        }
        store
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join(name))
    }

    pub fn doc(&self, name: &str) -> Option<&KdlDocument> {
        self.files.get(name).and_then(|file| file.doc.as_ref())
    }

    pub fn error(&self, name: &str) -> Option<&str> {
        self.files
            .get(name)
            .and_then(|file| file.problem.as_ref())
            .map(|problem| problem.detail.as_str())
    }

    pub fn problem(&self, name: &str) -> Option<&Problem> {
        self.files.get(name).and_then(|file| file.problem.as_ref())
    }

    pub fn writable(&self, name: &str) -> bool {
        self.files
            .get(name)
            .is_some_and(|file| file.doc.is_some() && file.problem.is_none())
    }

    pub fn edit(
        &mut self,
        name: &'static str,
        edit: impl FnOnce(&mut KdlDocument),
    ) -> Result<(), String> {
        let Some(path) = self.path(name) else {
            let error = "Couldn’t find a folder to save the config in.".to_owned();
            self.write_error = Some(error.clone());
            return Err(error);
        };
        if !self.writable(name) {
            let error = match self.files.get(name).and_then(|file| file.problem.as_ref()) {
                Some(problem) if problem.read => format!(
                    "{} could not be read, so nothing is written to it",
                    path.display()
                ),
                Some(_) => format!(
                    "{} does not parse, so nothing is written to it",
                    path.display()
                ),
                None => format!(
                    "{} has not been read, so nothing is written to it",
                    path.display()
                ),
            };
            self.write_error = Some(error.clone());
            return Err(error);
        }
        // Take the stored document and edit it in place, instead of deep-cloning
        // the whole document per edit: cloning a 1,000-rule config costs thousands
        // of allocations on the UI thread for every toggle. The pristine text
        // stays cached in the file's `text`, so a failed write or a panicking
        // closure restores the stored document exactly as it was — the file on
        // disk is untouched either way (the closure runs before any write, and
        // `write_atomic` leaves the old file whole on failure) — and so an edit
        // that serializes back to that text is recognized below as a no-op.
        let mut doc = self
            .files
            .get_mut(name)
            .and_then(|file| file.doc.take())
            .expect("writable checked the stored document");
        if let Err(payload) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| edit(&mut doc)))
        {
            drop(doc);
            self.restore_taken(name);
            std::panic::resume_unwind(payload);
        }
        let text = doc.to_string();
        // A closure that changed nothing (an empty edit, clearing a setting the
        // file never named, resetting a keybind to the default it already has)
        // serializes back to the cached pristine text. Reinstall the taken
        // document and stop: no temp write, rename, stamp or hash — the stamp
        // and text already on record describe exactly this text, and no write
        // is counted, so a read already in flight stays valid. Like any
        // successful edit, it clears the last write error.
        let file = self.files.get_mut(name).expect("writable checked the file");
        if file.text.as_deref() == Some(text.as_str()) {
            self.write_error = None;
            file.doc = Some(doc);
            return Ok(());
        }
        if let Err(err) = write_atomic(&path, &text) {
            self.write_error = Some(err.clone());
            drop(doc);
            self.restore_taken(name);
            return Err(err);
        }
        self.write_error = None;
        // A read that started before this write must not put the text it replaced back.
        self.writes += 1;
        let file = self.files.get_mut(name).expect("writable checked the file");
        file.doc = Some(doc);
        // Stamped with the text just written, so the watcher read that follows this
        // write compares hash-to-hash and is skipped as unchanged.
        file.stamp = stamp_of(&path).map(|mut stamp| {
            stamp.hash = Some(text_hash(&text));
            stamp
        });
        file.text = Some(text);
        file.problem = None;
        Ok(())
    }

    /// Puts a taken document back after its edit never reached the disk — a
    /// failed write, or a closure that panicked — so the stored document
    /// never shows an edit the file does not have: the document is re-parsed
    /// from the cached pristine text. If no text was cached or it no longer
    /// parses (a panicking parse counts as unavailable), the taken document
    /// is dropped and the stored document is left `None` — unwritable —
    /// rather than reinstalling the edited or half-edited document over text
    /// it does not match. The text is cleared with it, keeping the pair the
    /// invariant requires.
    fn restore_taken(&mut self, name: &'static str) {
        let pristine = self
            .files
            .get(name)
            .and_then(|file| file.text.as_deref())
            .and_then(|text| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    text.parse::<KdlDocument>()
                }))
                .ok()
                .and_then(|parsed| parsed.ok())
            });
        if let Some(file) = self.files.get_mut(name) {
            file.doc = pristine;
            if file.doc.is_none() {
                file.text = None;
            }
        }
    }

    /// Re-reads a file when it changes; the watcher reports which file changed, not what changed.
    pub fn watch(&mut self, wake: Waker) {
        #[cfg(target_arch = "wasm32")]
        let _ = wake;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(dir) = self.dir.clone() else {
                return;
            };
            let _ = fs::create_dir_all(&dir);
            self.reads.set_waker(wake.clone());
            let (tx, rx) = mpsc::channel();
            let watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    let sent = match event {
                        Ok(event) => {
                            if !reports_change(&event) {
                                return;
                            }
                            tx.send(WatchEvent::Changed)
                        }
                        Err(err) => tx.send(WatchEvent::Error(err.to_string())),
                    };
                    if sent.is_ok() {
                        wake();
                    }
                });
            let mut watcher = match watcher {
                Ok(watcher) => watcher,
                Err(err) => {
                    self.watch_failed(&err.to_string());
                    return;
                }
            };
            if let Err(err) = watcher.watch(&dir, notify::RecursiveMode::NonRecursive) {
                self.watch_failed(&err.to_string());
                return;
            }
            self.changes = Some(rx);
            self._watcher = Some(watcher);
        }
    }

    /// Records a watcher failure where the settings and rules surfaces already show write
    /// problems, once per failure: a store whose `write_error` already says something keeps
    /// that word, and a later successful edit clears this one like any other.
    fn watch_failed(&mut self, problem: &str) {
        if self.write_error.is_none() {
            self.write_error = Some(format!(
                "Couldn’t watch config files for changes: {problem}"
            ));
        }
    }

    /// Asks a worker to read both files, so a change the watcher reports lands in a later poll.
    fn ask(&mut self) {
        let wanted: Vec<(&'static str, PathBuf)> = [CONFIG, KEYBINDS]
            .into_iter()
            .filter_map(|name| self.path(name).map(|path| (name, path)))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.read_writes = self.writes;
        self.reads.request((), move |()| disk::read_all(wanted));
    }

    /// Installs what a worker read, skipping a file that is unchanged since the last read.
    /// Unchanged means the whole stamp matches — mtime, size and content hash — so a rewrite
    /// that keeps the first two inside one mtime tick still lands.
    fn land(&mut self, reads: Vec<Readback>) -> bool {
        let mut changed = false;
        for back in reads {
            if self
                .files
                .get(back.name)
                .is_some_and(|file| file.stamp == back.stamp)
            {
                continue;
            }
            self.install(back);
            changed = true;
        }
        changed
    }

    /// The startup read: `Store::at` may block, since no window is waiting on it yet.
    fn read(&mut self, name: &'static str) {
        if let Some(path) = self.path(name) {
            self.install(disk::read(name, path));
        }
    }

    fn install(&mut self, back: Readback) {
        let Readback {
            name,
            path,
            stamp,
            text,
        } = back;
        let (doc, problem, text) = match text {
            Ok(text) => match text.parse::<KdlDocument>() {
                Ok(doc) => (Some(doc), None, Some(text)),
                // Keep the last document that parsed, with its text; writing it back would
                // discard the user's edits in progress.
                Err(err) => (
                    self.files.get(name).and_then(|file| file.doc.clone()),
                    Some(syntax_problem(name, &path, &err)),
                    self.files.get(name).and_then(|file| file.text.clone()),
                ),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                (Some(KdlDocument::new()), None, Some(String::new()))
            }
            Err(err) => (
                self.files.get(name).and_then(|file| file.doc.clone()),
                Some(read_problem(name, &path, &err)),
                self.files.get(name).and_then(|file| file.text.clone()),
            ),
        };
        self.files.insert(
            name,
            Loaded {
                doc,
                problem,
                stamp,
                text,
            },
        );
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(reads) = self.reads.take() {
            // A write since the request already put the newer text in place.
            if self.read_writes == self.writes {
                changed = self.land(reads);
            }
        }
        let mut fired = false;
        let mut lost = false;
        let mut watch_errors: Vec<String> = Vec::new();
        if let Some(changes) = &self.changes {
            loop {
                match changes.try_recv() {
                    Ok(WatchEvent::Changed) => fired = true,
                    #[cfg(not(target_arch = "wasm32"))]
                    Ok(WatchEvent::Error(problem)) => watch_errors.push(problem),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        lost = true;
                        break;
                    }
                }
            }
        }
        for problem in watch_errors {
            self.watch_failed(&problem);
        }
        if lost {
            self.changes = None;
            // The sender hung up: no watcher will ever report a change again, which is a
            // failure to surface once, not a quiet end to watching.
            self.watch_failed("the watcher stopped");
        }
        if fired {
            // The read lands in a later poll, woken by its answer; this one reports no change.
            self.ask();
        }
        changed
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_config_schema_lists_every_setting() {
        let text = schema(CONFIG);
        for setting in crate::settings::Setting::ALL {
            assert!(
                text.contains(&format!(" {} ", setting.name())),
                "`{}` is missing from the config schema: {text}",
                setting.name()
            );
        }
    }

    #[test]
    fn diagnostics_count_kdl_byte_offsets_as_bytes() {
        let input = "// café\nsettings {\n    show-hidden #true\n}\n}\n";
        let extra = input.rfind("}\n").expect("the extra brace");
        assert_eq!(line_column(input, extra), (5, 1));
        let excerpt = excerpt("café x\n", 1, 1, 5);
        assert!(
            excerpt.contains("| ^^^^\n"),
            "a five-byte span over four characters draws four carets: {excerpt}"
        );
    }

    #[test]
    fn a_failed_atomic_rename_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG);
        std::fs::create_dir(&path).unwrap();
        assert!(write_atomic(&path, "settings {}\n").is_err());
        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }

    #[test]
    fn a_state_write_with_no_state_folder_reports_it() {
        let mut state = State::default();
        state.write("session {}\n");
        assert!(state.error().is_some(), "the lost write is reported");
    }

    #[test]
    fn a_watcher_runtime_error_is_reported() {
        let (tx, rx) = mpsc::channel();
        let mut store = Store::none();
        store.changes = Some(rx);
        tx.send(WatchEvent::Error("the watcher failed".to_owned()))
            .unwrap();
        assert!(!store.poll());
        let reported = store
            .write_error
            .clone()
            .expect("the watcher error is recorded");
        assert!(reported.contains("the watcher failed"), "{reported}");
    }

    #[test]
    fn editing_an_unreadable_config_says_it_could_not_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG);
        std::fs::create_dir(&path).unwrap();
        let mut store = Store::at(dir.path().to_path_buf());
        let error = store.edit(CONFIG, |_| {}).expect_err("the read failed");
        assert!(error.contains("could not be read"), "{error}");
        assert!(!error.contains("does not parse"), "{error}");
    }

    /// A watcher that hung up is recorded in `write_error` — where settings and rules already
    /// show write problems — once, and polling again does not replace or repeat it.
    #[test]
    fn a_lost_watcher_is_reported_once() {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let mut store = Store::none();
        store.changes = Some(rx);

        assert!(!store.poll());
        let reported = store
            .write_error
            .clone()
            .expect("the lost watcher is recorded");
        assert!(
            reported.starts_with("Couldn’t watch config files for changes"),
            "{reported}"
        );

        assert!(!store.poll());
        assert_eq!(
            store.write_error.as_deref(),
            Some(reported.as_str()),
            "a second poll neither repeats nor replaces the report"
        );
    }

    /// A failure never overwrites a write problem already on record: one clear message at a
    /// time, and a successful edit is what clears it.
    #[test]
    fn a_watcher_failure_never_overwrites_an_existing_write_error() {
        let mut store = Store::none();
        store.write_error = Some("Couldn’t write somewhere: no".to_owned());
        store.watch_failed("the watcher stopped");
        assert_eq!(
            store.write_error.as_deref(),
            Some("Couldn’t write somewhere: no")
        );
    }

    /// The store's own read opens the config file. Inotify reports that open as an access
    /// event, which must not count as a change, or every read asks for another read and the
    /// window never goes idle.
    #[test]
    fn reading_the_config_is_not_a_change_to_it() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG);
        std::fs::write(&path, "settings {\n    show-hidden #false\n}\n").unwrap();
        let mut store = Store::at(dir.path().to_path_buf());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let wake: Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        store.watch(wake);

        std::fs::write(&path, "settings {\n    show-hidden #true\n}\n").unwrap();
        let mut changed = false;
        for _ in 0..200 {
            if store.poll() {
                changed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(changed, "the write is read and lands");

        // After the write's own events drain, the store must go quiet: a read of the
        // changed config must not report another change and ask for another read. The
        // streak allows an event from the write itself to land late, but a self-triggering
        // read keeps counting up and never holds still.
        let mut quiet = 0usize;
        for _ in 0..100 {
            let before = wakes.load(Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(20));
            let _ = store.poll();
            if wakes.load(Ordering::Relaxed) == before {
                quiet += 1;
                if quiet >= 5 {
                    break;
                }
            } else {
                quiet = 0;
            }
        }
        assert!(
            quiet >= 5,
            "the store kept waking itself after the change landed: {} wakes",
            wakes.load(Ordering::Relaxed)
        );
    }

    /// Linux inotify maps `IN_CLOSE_WRITE` to `Access(Close(Write))`. A mapped overwrite
    /// can change the config with that event and no modify event, so a write-close must
    /// still reach the read for both config files, while read-side access events stay out.
    #[test]
    fn a_write_close_still_counts_as_a_config_change() {
        use notify::event::{AccessKind, AccessMode, DataChange, ModifyKind};
        use notify::{Event, EventKind};

        let event = |kind, name: &str| Event::new(kind).add_path(PathBuf::from(name));
        let close_write = || EventKind::Access(AccessKind::Close(AccessMode::Write));

        for name in [CONFIG, KEYBINDS] {
            assert!(
                reports_change(&event(close_write(), name)),
                "closing a write to {name} is a change"
            );
            assert!(
                reports_change(&event(
                    EventKind::Modify(ModifyKind::Data(DataChange::Any)),
                    name
                )),
                "a data change to {name} is a change"
            );
            assert!(
                !reports_change(&event(
                    EventKind::Access(AccessKind::Open(AccessMode::Any)),
                    name
                )),
                "opening {name} to read it is not a change"
            );
            assert!(
                !reports_change(&event(
                    EventKind::Access(AccessKind::Close(AccessMode::Read)),
                    name
                )),
                "closing a read of {name} is not a change"
            );
            assert!(
                !reports_change(&event(EventKind::Access(AccessKind::Read), name)),
                "a read of {name} is not a change"
            );
        }
        assert!(
            !reports_change(&event(close_write(), "other.kdl")),
            "another file's write is not a config change"
        );
    }

    /// Linux reports a close after opening the config for writing as
    /// `Access(Close(Write))`, with no modify event when nothing was written. Opening
    /// it for write and closing it again must still wake the store.
    #[cfg(target_os = "linux")]
    #[test]
    fn closing_a_config_write_wakes_the_store() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CONFIG);
        std::fs::write(&path, "settings {\n    show-hidden #false\n}\n").unwrap();
        let mut store = Store::at(dir.path().to_path_buf());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let wake: Waker = Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        store.watch(wake);

        let before = wakes.load(Ordering::Relaxed);
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        drop(file);

        let mut woke = false;
        for _ in 0..200 {
            if wakes.load(Ordering::Relaxed) > before {
                woke = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(woke, "closing a write to the config must wake the store");
    }

    /// Size and mtime can both survive a same-length rewrite inside one mtime tick; the
    /// content hash in the stamp is what still tells the new text from the old.
    #[test]
    fn same_size_and_mtime_with_different_text_still_lands() {
        let back = |text: &str| Readback {
            name: CONFIG,
            path: PathBuf::from(CONFIG),
            stamp: Some(Stamp {
                modified: Some(std::time::SystemTime::UNIX_EPOCH),
                len: 9,
                hash: Some(text_hash(text)),
            }),
            text: Ok(text.to_owned()),
        };
        let mut store = Store::none();

        assert!(
            store.land(vec![back("a \"11111\"\n")]),
            "the first read lands"
        );
        assert!(
            !store.land(vec![back("a \"11111\"\n")]),
            "the same text under the same stamp is unchanged and skipped"
        );
        assert!(
            store.land(vec![back("a \"22222\"\n")]),
            "same size, same mtime, different text: the hash differs, so it lands"
        );
        let doc = store.doc(CONFIG).expect("the landed document");
        assert!(
            doc.to_string().contains("22222"),
            "the new text is the one installed: {doc}"
        );
    }

    /// `edit` takes the stored document instead of cloning it, so a panicking
    /// closure must put it back: the panic propagates, the document on record
    /// is as it was, and the store stays writable — never left with `None`.
    #[test]
    fn a_panicking_edit_restores_the_stored_document() {
        let dir = tempfile::tempdir().unwrap();
        let original = "settings {\n    show-hidden #false\n}\n";
        std::fs::write(dir.path().join(CONFIG), original).unwrap();
        let mut store = Store::at(dir.path().to_path_buf());

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = store.edit(CONFIG, |doc| {
                doc.nodes_mut().clear();
                panic!("the edit blows up");
            });
        }));
        assert!(panicked.is_err(), "the closure's panic propagates");
        assert!(
            store.writable(CONFIG),
            "the store is not left without a document"
        );
        assert_eq!(
            store
                .doc(CONFIG)
                .expect("the restored document")
                .to_string(),
            original,
            "the stored document is as it was, not half-edited"
        );
        store
            .edit(CONFIG, |_| {})
            .expect("a later edit still succeeds");
    }

    /// A failed write restores the stored document as it was: callers re-derive
    /// their in-memory state from `doc`, so an edit that never reached the file
    /// must not show there either. A folder standing at the target path refuses
    /// the atomic rename, which is the failure under test.
    #[test]
    fn a_failed_write_restores_the_stored_document() {
        let dir = tempfile::tempdir().unwrap();
        let original = "settings {\n    show-hidden #false\n}\n";
        let path = dir.path().join(CONFIG);
        std::fs::write(&path, original).unwrap();
        let mut store = Store::at(dir.path().to_path_buf());
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();

        assert!(
            store.edit(CONFIG, |doc| doc.nodes_mut().clear()).is_err(),
            "the rename over a folder fails"
        );
        assert!(store.write_error.is_some(), "and the failure is recorded");
        assert!(store.writable(CONFIG), "the store keeps its document");
        assert_eq!(
            store
                .doc(CONFIG)
                .expect("the restored document")
                .to_string(),
            original,
            "the stored document is as it was, not the unwritten edit"
        );
    }

    /// An edit that changes nothing must not rewrite the file: clearing a
    /// setting the file does not name (a reset of an already-default setting)
    /// and an empty closure both serialize back to the cached pristine text,
    /// so the store reinstalls the taken document without writing, stamping
    /// or counting a write — while a real change still lands on disk.
    #[test]
    fn an_edit_that_changes_nothing_leaves_the_file_alone() {
        use crate::settings::{Setting, Settings};

        let dir = tempfile::tempdir().unwrap();
        let original = "settings {\n    show-hidden #false\n}\n";
        let path = dir.path().join(CONFIG);
        std::fs::write(&path, original).unwrap();
        let mut store = Store::at(dir.path().to_path_buf());
        let modified = std::fs::metadata(&path)
            .expect("the fixture file")
            .modified()
            .expect("its mtime");
        let stamp = store
            .files
            .get(CONFIG)
            .and_then(|file| file.stamp)
            .expect("the read fixture is stamped");
        store.write_error = Some("an earlier problem".to_owned());

        store
            .edit(CONFIG, |doc| Settings::clear(doc, Setting::GridLayout))
            .expect("clearing an absent setting is a successful no-op");
        store
            .edit(CONFIG, |_| {})
            .expect("an empty edit is a successful no-op");

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            original,
            "the file's content is untouched"
        );
        assert_eq!(
            std::fs::metadata(&path)
                .expect("the fixture file")
                .modified()
                .expect("its mtime"),
            modified,
            "and so is its mtime: nothing was rewritten"
        );
        assert_eq!(
            store.files.get(CONFIG).and_then(|file| file.stamp),
            Some(stamp),
            "the stamp still describes the text on disk"
        );
        assert_eq!(store.writes, 0, "no write was counted");
        assert!(
            store.write_error.is_none(),
            "a successful no-op clears the last error like any successful edit"
        );
        assert!(store.writable(CONFIG), "the taken document was put back");
        assert_eq!(
            store.doc(CONFIG).expect("the stored document").to_string(),
            original,
            "the stored document is as it was"
        );

        store
            .edit(CONFIG, |doc| doc.nodes_mut().clear())
            .expect("a real change still writes");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "",
            "the real change reached the disk"
        );
        assert_eq!(store.writes, 1, "and is counted as the write it is");
    }

    /// Perf bench (print-only): the wall time one `Store::edit` toggle takes on
    /// documents holding 0, 100 and 1,000 entry rules — a settings flip through
    /// `Settings::write`, as `save_setting` drives it per click, plus no-op
    /// variants (an empty closure, and clearing a setting the file does not
    /// name, as a reset of an already-default setting does) that isolate the
    /// fixed per-edit overhead (serialize, write, stamp) from the setting's
    /// own write. The toggle really rewrites the file every iteration, as on
    /// the UI thread; the no-op arms must leave the file's mtime and content
    /// alone, which is checked across both and asserted only after every
    /// size has printed, so a baseline run still reports all its medians
    /// before it fails. Run with:
    /// `cargo test --release perf_config_edit -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "perf bench: cargo test --release perf_config_edit -- --ignored --nocapture --test-threads=1"]
    fn perf_config_edit() {
        use crate::settings::{Setting, Settings};
        use std::hint::black_box;
        use std::time::Instant;

        fn median_p95(samples: &mut [f64]) -> (f64, f64) {
            samples.sort_by(|a, b| a.partial_cmp(b).expect("bench samples are finite"));
            (
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
            )
        }

        const ITERATIONS: usize = 200;
        // Checked after every size has printed (see the doc comment), so a
        // baseline run reports all its medians before failing this.
        let mut noop_left_file_alone = true;
        for rules in [0usize, 100, 1000] {
            let dir = tempfile::tempdir().expect("a tempdir for the bench config");
            let mut text = String::from("settings {\n    show-hidden #false\n}\n");
            for i in 0..rules {
                text.push_str(&format!(
                    "entry-rule \"rule-{i}\" {{\n    match path=\"~/bench-{i}/**\" name=\"*.log\"\n    exclude path=\"~/bench-{i}/keep/**\"\n    hidden #true\n}}\n"
                ));
            }
            std::fs::write(dir.path().join(CONFIG), &text).expect("the bench config writes");
            let mut store = Store::at(dir.path().to_path_buf());
            assert_eq!(
                store
                    .doc(CONFIG)
                    .expect("the bench config parses")
                    .nodes()
                    .len(),
                rules + 1,
                "the fixture holds the settings block plus every entry rule"
            );

            let mut settings = Settings::default();
            let mut toggle_one = |store: &mut Store, flip: bool| {
                settings.show_hidden = flip;
                let started = Instant::now();
                let result = store.edit(CONFIG, |doc| settings.write(doc, Setting::ShowHidden));
                let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                black_box(result).expect("the bench toggle writes");
                elapsed
            };
            for i in 0..5 {
                toggle_one(&mut store, i % 2 == 0);
            }
            let mut toggle_ms: Vec<f64> = (0..ITERATIONS)
                .map(|i| toggle_one(&mut store, i % 2 == 0))
                .collect();

            // The no-op arms below must not touch the file: capture it whole
            // (content and mtime) before them and compare after both.
            let path = dir.path().join(CONFIG);
            let before_text = std::fs::read_to_string(&path).expect("the bench config reads back");
            let before_modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok();

            let empty_one = |store: &mut Store| {
                let started = Instant::now();
                let result = store.edit(CONFIG, |_| {});
                let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                black_box(result).expect("the bench empty edit writes");
                elapsed
            };
            for _ in 0..5 {
                empty_one(&mut store);
            }
            let mut empty_ms: Vec<f64> = (0..ITERATIONS).map(|_| empty_one(&mut store)).collect();

            // Clearing a setting the fixture never names (only `show-hidden`
            // is in it) is the reset-of-an-already-default path: it changes
            // no node, so it too must leave the file alone.
            let clear_one = |store: &mut Store| {
                let started = Instant::now();
                let result = store.edit(CONFIG, |doc| Settings::clear(doc, Setting::GridLayout));
                let elapsed = started.elapsed().as_secs_f64() * 1_000.0;
                black_box(result).expect("the bench clear edit writes");
                elapsed
            };
            for _ in 0..5 {
                clear_one(&mut store);
            }
            let mut clear_ms: Vec<f64> = (0..ITERATIONS).map(|_| clear_one(&mut store)).collect();

            let after_text = std::fs::read_to_string(&path).expect("the bench config reads back");
            let after_modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok();
            let noop_unchanged = after_text == before_text && after_modified == before_modified;
            noop_left_file_alone &= noop_unchanged;

            let (toggle_median, toggle_p95) = median_p95(&mut toggle_ms);
            let (empty_median, empty_p95) = median_p95(&mut empty_ms);
            let (clear_median, clear_p95) = median_p95(&mut clear_ms);
            eprintln!(
                "perf_config_edit rules={rules} bytes={} toggle_median_ms={toggle_median:.3} \
                 toggle_p95_ms={toggle_p95:.3} empty_median_ms={empty_median:.3} \
                 empty_p95_ms={empty_p95:.3} clear_median_ms={clear_median:.3} \
                 clear_p95_ms={clear_p95:.3} noop_unchanged={noop_unchanged} \
                 iterations={ITERATIONS}",
                text.len()
            );
        }
        assert!(
            noop_left_file_alone,
            "a no-op edit rewrote the config file (its mtime or content changed)"
        );
    }
}
