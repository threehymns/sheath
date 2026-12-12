use crate::app::App;
use crate::vfs as fs;
use rune::{ClipboardOffer, Tx};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

fn free_name_with(dir: &Path, name: &str, suffix: &str, is_dir: bool) -> String {
    // A folder's dots are part of its name, not an extension: `photos.2024` duplicates to
    // `photos.2024 copy`, where a file splits at its last dot and keeps the extension last.
    let (stem, extension) = if is_dir {
        (name, "")
    } else {
        match name.rfind('.') {
            Some(0) | None => (name, ""),
            Some(at) => name.split_at(at),
        }
    };
    let mut candidate = format!("{stem} {suffix}{extension}");
    let mut n = 2;
    while fs::lexists(&dir.join(&candidate)) {
        candidate = format!("{stem} {suffix} {n}{extension}");
        n += 1;
    }
    candidate
}

fn free_name(dir: &Path, name: &str, is_dir: bool) -> String {
    free_name_with(dir, name, "copy", is_dir)
}

/// A name folded for collision planning: lowercased, ß expanded, and combining marks
/// stripped, so normalization twins (`café` composed and decomposed) plan as one name on a
/// volume that would treat them as the same file. An approximation of filesystem folding,
/// not Unicode's full case folding.
pub(super) fn folded_name(name: &str) -> String {
    let mut folded = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '\u{0300}'..='\u{036f}' => {}
            '\u{00df}' => folded.push_str("ss"),
            other => {
                for lower in other.to_lowercase() {
                    folded.push(match lower {
                        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
                        'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
                        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
                        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
                        'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
                        'ý' | 'ÿ' => 'y',
                        'ñ' => 'n',
                        'ç' | 'ć' | 'č' => 'c',
                        'š' | 'ş' => 's',
                        'ž' | 'ź' | 'ż' => 'z',
                        'đ' => 'd',
                        'ł' => 'l',
                        _ => lower,
                    });
                }
            }
        }
    }
    folded
}

/// The name a paste takes in `dir`: the source's own when that name is free there, a numbered
/// copy only when something already holds it. Pasting into the folder the item came from holds
/// its own name, so it numbers like a duplicate; pasting anywhere else keeps the name.
pub(super) fn paste_name(dir: &Path, name: &str, is_dir: bool) -> String {
    if fs::lexists(&dir.join(name)) {
        free_name(dir, name, is_dir)
    } else {
        name.to_owned()
    }
}

/// Whether two paths name the same folder, spelled however they came: canonical when the disk
/// answers, lexical otherwise.
pub(super) fn same_folder(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether copying or moving the real folder at `source` into `destination` would put it inside
/// itself. A link is a leaf whoever copies it, so only a folder that is not a link can swallow
/// its own destination.
pub(super) fn into_itself(source: &Path, destination: &Path) -> bool {
    if fs::is_symlink(source) || !fs::is_dir(source) {
        return false;
    }
    match (fs::canonicalize(source), fs::canonicalize(destination)) {
        (Ok(source), Ok(destination)) => destination.starts_with(&source),
        _ => destination.starts_with(source),
    }
}

/// The MIME type GNOME file managers read to tell a cut from a copy, and KDE's equivalent.
const GNOME_COPY_MIME: &str = "x-special/gnome-copied-files";
const KDE_CUT_MIME: &str = "application/x-kde-cutselection";

/// Whether a GNOME copied-files payload marks a cut: its first line is `cut` or `copy`.
fn gnome_cut(data: Option<&[u8]>) -> Option<bool> {
    let data = data?;
    let first = data.split(|b| *b == b'\n').next()?;
    let first = first.strip_suffix(b"\r").unwrap_or(first);
    match first {
        b"cut" => Some(true),
        b"copy" => Some(false),
        _ => None,
    }
}

/// The files a GNOME clipboard payload names: its URI lines are this offer's own file
/// list, read beside the cut marker in the same payload so the two can never come from
/// different clipboard offers.
fn gnome_files(data: &[u8]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for (index, line) in data.split(|&b| b == b'\n').enumerate() {
        if index == 0 {
            continue;
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(rest) = line.strip_prefix(b"file://") else {
            continue;
        };
        let Some(path) = uri_rest_to_path(rest) else {
            continue;
        };
        files.push(path);
    }
    files
}

fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 3 <= bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[at + 1..at + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// The path a `file://` URI's rest (after the scheme) names, or None for a foreign host:
/// on Unix only an empty or `localhost` authority is a local path — stripping a remote
/// host would silently retarget the paste at a same-named local file.
#[cfg(unix)]
fn uri_rest_to_path(rest: &[u8]) -> Option<PathBuf> {
    if rest.starts_with(b"/") {
        return Some(path_from_bytes(percent_decode(rest)));
    }
    let at = rest.iter().position(|&b| b == b'/')?;
    let host = &rest[..at];
    if host.is_empty() || host == b"localhost" {
        Some(path_from_bytes(percent_decode(&rest[at..])))
    } else {
        None
    }
}

/// The Windows form of the same decoder: a drive URI's leading slash is dropped
/// (`file:///C:/...` is `C:\...`), and a named authority becomes a UNC path.
#[cfg(not(unix))]
fn uri_rest_to_path(rest: &[u8]) -> Option<PathBuf> {
    if let Some(after_slash) = rest.strip_prefix(b"/") {
        let raw = if after_slash.len() >= 2
            && after_slash[0].is_ascii_alphabetic()
            && after_slash[1] == b':'
        {
            after_slash
        } else {
            rest
        };
        let decoded = percent_decode(raw);
        return Some(PathBuf::from(
            String::from_utf8_lossy(&decoded).replace('/', "\\"),
        ));
    }
    let at = rest.iter().position(|&b| b == b'/')?;
    let host = &rest[..at];
    if host.is_empty() {
        let decoded = percent_decode(&rest[at..]);
        return Some(PathBuf::from(
            String::from_utf8_lossy(&decoded).replace('/', "\\"),
        ));
    }
    let tail = String::from_utf8_lossy(&percent_decode(&rest[at + 1..])).replace('/', "\\");
    Some(PathBuf::from(format!(
        "\\\\{}\\{}",
        String::from_utf8_lossy(host),
        tail
    )))
}

/// One `file://` URI per path, percent-encoded, CRLF-terminated: the `text/uri-list` shape
/// every file manager reads.
fn uri_list(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for path in paths {
        out.push_str(&file_uri(path));
        out.push_str("\r\n");
    }
    out
}

/// A `file://` URI built from raw path bytes, percent-encoding everything the text form
/// keeps only as characters — byte for byte, so invalid UTF-8 survives intact.
#[cfg(unix)]
fn file_uri_bytes(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len());
    for &b in bytes {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b':' | b'/'
                    | b'-'
                    | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b'@'
            );
        if keep {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    if bytes.starts_with(b"//") {
        // A UNC path: the server becomes the URI's authority.
        format!("file://{}", encoded.trim_start_matches('/'))
    } else if bytes.first() == Some(&b'/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn file_uri(path: &Path) -> String {
    // On Unix the URI is built from the path's own bytes: a name that is not valid UTF-8
    // percent-encodes byte for byte instead of collapsing to U+FFFD, which would name a
    // different file. Backslashes are data there and encode as `%5C`.
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        file_uri_bytes(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        // Backslashes are separators on Windows: only there are they turned into `/`.
        let text = path.display().to_string().replace('\\', "/");
        let mut encoded = String::with_capacity(text.len());
        for ch in text.chars() {
            let keep = ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    ':' | '/'
                        | '-'
                        | '.'
                        | '_'
                        | '~'
                        | '!'
                        | '$'
                        | '&'
                        | '\''
                        | '('
                        | ')'
                        | '*'
                        | '+'
                        | ','
                        | ';'
                        | '='
                        | '@'
                );
            if keep {
                encoded.push(ch);
            } else {
                for byte in ch.to_string().bytes() {
                    encoded.push_str(&format!("%{byte:02X}"));
                }
            }
        }
        match text.strip_prefix("//") {
            // A UNC path: the server becomes the URI's authority.
            Some(_) => format!("file://{}", encoded.trim_start_matches('/')),
            None if text.starts_with('/') => format!("file://{encoded}"),
            None => format!("file:///{encoded}"),
        }
    }
}

/// The offer a Copy or Cut writes to the system clipboard: the files as a URI list, the
/// cut/copy markers other file managers read, and the paths as text for a terminal paste.
fn clipboard_offer(paths: &[PathBuf], cut: bool) -> ClipboardOffer {
    let text_paths: Vec<String> = paths.iter().map(|path| copy_path(path)).collect();
    ClipboardOffer::new()
        .files(paths.iter().cloned())
        .mime(
            GNOME_COPY_MIME,
            format!(
                "{}\r\n{}",
                if cut { "cut" } else { "copy" },
                uri_list(paths)
            ),
        )
        .mime(
            KDE_CUT_MIME,
            if cut { b"1".to_vec() } else { b"0".to_vec() },
        )
        .text(text_paths.join("\n"))
}

/// A path quoted for a POSIX shell, as it would be typed: a plain path stays plain (a leading
/// `~` keeps its meaning from `copy_path`), and anything with a space or a metacharacter is
/// single-quoted with embedded quotes escaped the POSIX way.
pub(super) fn shell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-' | b'~'
                )
        });
    if plain {
        return path.to_owned();
    }
    // A leading `~/` must stay outside the quotes or the tilde stops expanding — and the
    // slash with it: `~'/rest'` is a literal relative path to Bash, while `~/'rest'`
    // expands under $HOME and joins into one shell word.
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("~/{}", shell_quote(rest));
    }
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('\'');
    for ch in path.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// A path as it would be typed in a shell: under the home folder it starts at `~`.
///
/// Windows shells don't expand a leading tilde, so there the path stays absolute.
#[cfg(not(target_os = "windows"))]
pub(super) fn copy_path(path: &Path) -> String {
    App::short_path(path)
}

#[cfg(target_os = "windows")]
pub(super) fn copy_path(path: &Path) -> String {
    path.display().to_string()
}

/// A link at `to` storing `target` exactly as given. `target_is_dir` is the one thing a
/// Windows link needs that the stored target may not say (a relative target reads against the
/// folder the link sits in, which the caller resolves).
#[cfg(unix)]
fn make_link_at(target: &Path, to: &Path, _target_is_dir: bool) -> io::Result<()> {
    std::os::unix::fs::symlink(target, to)
}

#[cfg(windows)]
fn make_link_at(target: &Path, to: &Path, target_is_dir: bool) -> io::Result<()> {
    if target_is_dir {
        std::os::windows::fs::symlink_dir(target, to)
    } else {
        std::os::windows::fs::symlink_file(target, to)
    }
}

#[cfg(not(any(unix, windows)))]
fn make_link_at(_target: &Path, _to: &Path, _target_is_dir: bool) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this platform has no links",
    ))
}

fn make_link(from: &Path, to: &Path) -> io::Result<()> {
    make_link_at(from, to, fs::is_dir(from))
}

/// Copies `from` to `to`, which must not already be there: the destination is claimed
/// exclusively (a created folder, a `create_new` file), so a failure cleans up only what
/// this copy itself made and leaves another process's entry at `to` untouched.
pub(super) fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    copy_entry_inner(from, to)
}

/// The error a failed copy reports when removing its own partial destination also failed:
/// the cleanup failure rides along in the message, so a caller rolling back a batch can
/// tell a residual partial copy (this copy made it and could not remove it) from a
/// destination that merely blocked the copy.
fn copy_cleanup_error(to: &Path, err: io::Error) -> io::Error {
    match remove_copied_entry(to) {
        Ok(()) => err,
        Err(cleanup) => io::Error::new(
            err.kind(),
            format!("{err}; could not remove the partial copy: {cleanup}"),
        ),
    }
}

/// Removes a destination this copy created, first restoring owner access on its
/// directories: a completed child folder may already carry the source's read-only
/// permissions, under which its partial contents could not be deleted. Source
/// permissions on copies that complete are untouched by this.
pub(super) fn remove_copied_entry(path: &Path) -> io::Result<()> {
    fn restore_owner_access(path: &Path) {
        if fs::is_symlink(path) || !fs::is_dir(path) {
            return;
        }
        #[cfg(all(unix, not(target_arch = "wasm32")))]
        if let Ok(meta) = fs::metadata(path) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(
                path,
                fs::Permissions::from_mode(meta.permissions().mode() | 0o700),
            );
        }
        #[cfg(all(not(unix), not(target_arch = "wasm32")))]
        if let Ok(meta) = fs::metadata(path) {
            let mut permissions = meta.permissions();
            permissions.set_readonly(false);
            let _ = fs::set_permissions(path, permissions);
        }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                restore_owner_access(&entry.path());
            }
        }
    }
    restore_owner_access(path);
    remove_entry(path)
}

pub(super) fn remove_entry(path: &Path) -> io::Result<()> {
    if fs::is_symlink(path) || !fs::is_dir(path) {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    }
}

/// Whether a rename failed only because the two paths live on different volumes, which a
/// copy followed by a removal crosses the way `mv` does.
fn cross_device(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::CrossesDevices
        || match err.raw_os_error() {
            // EXDEV on Unix, ERROR_NOT_SAME_DEVICE on Windows.
            Some(18) => cfg!(unix),
            Some(17) => cfg!(windows),
            _ => false,
        }
}

/// Moves `from` to `to`, by rename where the volumes allow it and by copy-then-remove where
/// they do not: a move between volumes is a copy whose original then goes away, and a failed
/// copy leaves both sides as they were.
pub(super) fn rename_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(err) if cross_device(&err) => {
            copy_entry(from, to)?;
            // A removal failure is the caller's to hear about: the copy at `to` stands
            // either way (a recursive removal may already have taken some of the source,
            // so rolling the destination back could lose the only whole copy).
            remove_entry(from)
        }
        Err(err) => Err(err),
    }
}

fn copy_entry_inner(from: &Path, to: &Path) -> io::Result<()> {
    if fs::is_symlink(from) {
        // A link copies as a link, target stored verbatim: dereferencing would turn a link to
        // a folder into a tree of its target (and a link to an ancestor into a descent that
        // only stops at the path-length limit), and a dangling link would fail the copy.
        let target = fs::read_link(from)?;
        let target_is_dir = if target.is_absolute() {
            fs::is_dir(&target)
        } else {
            from.parent()
                .is_some_and(|dir| fs::is_dir(&dir.join(&target)))
        };
        return make_link_at(&target, to, target_is_dir);
    }
    if fs::is_dir(from) {
        if into_itself(from, to) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a folder can't copy into itself",
            ));
        }
        // The destination is claimed before the source is listed, so the name check a
        // caller made moments ago has the shortest window to be raced in; `create_dir`
        // fails exclusive, and that failure touches nothing that was already there.
        create_restricted_dir(to)?;
        let copied = (|| {
            let entries: Vec<PathBuf> = fs::read_dir(from)?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<io::Result<Vec<_>>>()?;
            for entry in &entries {
                let name = entry.file_name().expect("a listed entry has a name");
                copy_entry(entry, &to.join(name))?;
            }
            // The source folder's own permissions land only now, after its children:
            // created restrictive (above), it never stands at the umask's looser mode
            // with copied contents inside and never widens a 0700 folder to 0755 after.
            #[cfg(not(target_arch = "wasm32"))]
            {
                fs::set_permissions(to, fs::metadata(from)?.permissions())?;
            }
            Ok(())
        })();
        // Only the folder this invocation created is removed, and a failed removal is
        // reported with the copy's own error rather than discarded.
        match copied {
            Ok(()) => Ok(()),
            Err(err) => Err(copy_cleanup_error(to, err)),
        }
    } else {
        // Only a regular file streams: a device or fifo would copy forever (or until
        // the disk fills) instead of failing like the missing file next to it.
        if !fs::metadata(from)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        copy_file(from, to)
    }
}

/// Creates a directory exclusively at restrictive permissions, so a copied folder never
/// stands at the umask's mode with contents inside; the source's own permissions are
/// applied after its children land, as the file copy does for files.
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn create_restricted_dir(to: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(to)
}

#[cfg(not(all(not(target_arch = "wasm32"), unix)))]
fn create_restricted_dir(to: &Path) -> io::Result<()> {
    fs::create_dir(to)
}

/// Creates `to` exclusively at restrictive permissions, so no reader can see the source's
/// contents at a looser mode between creation and the copy tightening them (the source's
/// own permissions are still applied after the copy).
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn create_restricted(to: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
}

#[cfg(all(not(target_arch = "wasm32"), not(unix)))]
fn create_restricted(to: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new().write(true).create_new(true).open(to)
}

/// Copies one file to a destination claimed with `create_new`, so a name another process
/// took first is never overwritten and a half-copy is removed only when this copy made it.
#[cfg(not(target_arch = "wasm32"))]
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut dest = create_restricted(to)?;
    let copied: io::Result<()> = io::copy(&mut source, &mut dest)
        .and_then(|_| dest.set_permissions(source.metadata()?.permissions()));
    drop(dest);
    match copied {
        Ok(()) => Ok(()),
        Err(err) => Err(copy_cleanup_error(to, err)),
    }
}

/// The web build's tree has no `create_new`: the name is checked, then the copy runs, and
/// a failure removes what the copy may have made.
#[cfg(target_arch = "wasm32")]
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::lexists(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the destination already exists",
        ));
    }
    let copied = fs::copy(from, to).map(|_| ());
    match copied {
        Ok(()) => Ok(()),
        Err(err) => Err(copy_cleanup_error(to, err)),
    }
}

impl App {
    /// Archives are read-only: their rows carry paths no write follows, so a command that
    /// changes files stops with a sentence instead of a failed system call.
    pub(super) fn archive_read_only(&mut self) -> bool {
        if self.in_archive() {
            self.error = Some("An archive is read-only. Extract a copy to change it.".into());
            true
        } else {
            false
        }
    }

    pub fn new_file(&mut self, _tx: &mut Tx) {
        // A picker writes no files: making a folder is the one change its dialog allows, and
        // this guard keeps a stale menu or a bound chord from reaching the rest.
        if self.pick.is_some() {
            return;
        }
        if self.archive_read_only() {
            return;
        }
        let mut name = "New File.txt".to_owned();
        let mut n = 2;
        while fs::exists(&self.cwd.join(&name)) {
            name = format!("New File {n}.txt");
            n += 1;
        }
        match fs::write(self.cwd.join(&name), "") {
            Ok(()) => {
                self.pending_select = Some((vec![super::entry::row_id(None, &name)], true));
                self.reload();
                self.clear_error();
            }
            Err(err) => self.error = Some(format!("Couldn’t create “{name}”: {err}")),
        }
    }

    pub fn copy_names(&mut self, tx: &mut Tx) {
        let names: Vec<String> = self
            .selected_ids()
            .iter()
            .filter_map(|id| self.entry_name(id).map(str::to_owned))
            .collect();
        if names.is_empty() {
            return;
        }
        tx.copy(names.join("\n"));
        self.clear_error();
    }

    pub fn copy_paths(&mut self, tx: &mut Tx) {
        let paths: Vec<String> = self
            .selected_ids()
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .map(|(path, _, _)| copy_path(&path))
            .collect();
        if paths.is_empty() {
            return;
        }
        tx.copy(paths.join("\n"));
        self.clear_error();
    }
    pub fn new_folder(&mut self, tx: &mut Tx) {
        let dir = self.cwd.clone();
        self.new_folder_in(dir, tx);
    }

    /// Makes a folder in `dir`, whichever folder that is: the folder on screen gets the usual
    /// pick-and-select landing, another folder (the row menu's "make one in here") just gets
    /// the folder.
    pub fn new_folder_in(&mut self, dir: PathBuf, tx: &mut Tx) {
        if self.archive_read_only() {
            return;
        }
        let in_cwd = dir == self.cwd;
        let base = if in_cwd { self.cwd.clone() } else { dir };
        let mut name = "New Folder".to_owned();
        let mut n = 2;
        while fs::lexists(&base.join(&name)) {
            name = format!("New Folder {n}");
            n += 1;
        }
        let path = base.join(&name);
        match fs::create_dir(&path) {
            Ok(()) => {
                self.clear_error();
                if in_cwd && self.pick_created_folder(path, &name, tx) {
                    return;
                }
                if in_cwd {
                    self.pending_select = Some((vec![super::entry::row_id(None, &name)], true));
                    self.reload();
                }
            }
            Err(err) => self.error = Some(format!("Couldn’t create “{name}”: {err}")),
        }
    }

    pub fn copy_selection(&mut self, cut: bool, tx: &mut Tx) {
        if self.archive_read_only() {
            return;
        }
        let paths: Vec<PathBuf> = self
            .selected_ids()
            .iter()
            .filter_map(|id| self.entry_snapshot(id))
            .map(|(path, _, _)| path)
            .collect();
        if paths.is_empty() {
            return;
        }
        // The system clipboard gets the same offer: file URLs for another file manager, the
        // GNOME/KDE cut markers so it knows a cut from a copy, and the paths as text for a
        // terminal. The app's own clipboard keeps the cut-dimming and the fallback paste.
        tx.copy_formats(clipboard_offer(&paths, cut));
        self.clipboard = Some(Clipboard { paths, cut });
        self.clear_error();
    }

    pub fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.cut && clipboard.paths.iter().any(|p| p == path))
    }

    // A single chosen folder takes the paste; anything else lands in the folder on screen.
    fn paste_destination(&self) -> PathBuf {
        let ids = self.selected_ids();
        if let [id] = ids.as_slice()
            && let Some((path, _, true)) = self.entry_snapshot(id)
        {
            return path;
        }
        self.cwd.clone()
    }

    /// Pastes into the chosen destination, system clipboard first: files another app copied
    /// (with the GNOME/KDE cut markers read before them) land here, and only when the system
    /// clipboard holds no files does the app's own clipboard answer. The destination is the
    /// one the press chose, captured before the reads go out.
    pub fn paste(&mut self, tx: &mut Tx) {
        self.paste_to(None, tx);
    }

    /// Pastes into the folder on screen whatever is selected: the empty-space menu's Paste
    /// answers for this folder, and a folder row selected elsewhere must not silently take it.
    pub fn paste_here(&mut self, tx: &mut Tx) {
        self.paste_to(Some(self.cwd.clone()), tx);
    }

    fn paste_to(&mut self, here: Option<PathBuf>, tx: &mut Tx) {
        if self.archive_read_only() {
            return;
        }
        let destination = here.unwrap_or_else(|| self.paste_destination());
        // The destination was the press's; the clipboard and the folder it answers for are
        // the press's too — reads landing frames later must not paste a newer hold, or
        // number its arrivals against a cwd the window has since left.
        let origin_cwd = self.cwd.clone();
        let internal = self.clipboard.clone();
        tx.read_clipboard_format(
            GNOME_COPY_MIME,
            move |s: &mut App, data, tx| match gnome_cut(data.as_deref()) {
                // Marker and file list come from this one payload: a clipboard change
                // between two reads can never pair one offer's cut with another's files.
                Some(cut) => {
                    let payload = data.as_deref().unwrap_or(&[]);
                    let files = gnome_files(payload);
                    if files.is_empty() {
                        // An offer was there but named nothing usable here (every URI
                        // was a foreign host's): the held internal cut must not answer
                        // in its place and move the wrong files.
                        if payload.windows(7).any(|window| window == b"file://") {
                            // Deferred against the folder this paste started in only
                            // while a refresh is actually outstanding, so that read
                            // cannot overwrite the refusal with its own (empty) error
                            // when it lands; with none in flight the refusal simply
                            // shows, and a later successful action's clear expires it.
                            let message = "Those files are on another machine.".to_owned();
                            if s.is_scanning() {
                                s.deferred_error = Some((origin_cwd.clone(), message.clone()));
                            }
                            s.error = Some(message);
                        } else if let Some(held) = internal {
                            s.paste_paths(&held.paths, held.cut, destination, origin_cwd);
                        }
                    } else {
                        s.paste_paths(&files, cut, destination, origin_cwd);
                    }
                }
                // A KDE-only offer's marker carries no paths, so its files still come
                // from the clipboard read that follows.
                None => tx.read_clipboard_format(KDE_CUT_MIME, move |s: &mut App, data, tx| {
                    let cut = data.as_deref() == Some(b"1".as_slice());
                    s.paste_system_files(cut, destination, origin_cwd, internal, tx);
                }),
            },
        );
    }

    fn paste_system_files(
        &mut self,
        cut: bool,
        destination: PathBuf,
        origin_cwd: PathBuf,
        internal: Option<Clipboard>,
        tx: &mut Tx,
    ) {
        tx.read_clipboard(move |s: &mut App, content, _| {
            let files: Vec<PathBuf> = content.files().to_vec();
            if files.is_empty() {
                if let Some(held) = internal {
                    s.paste_paths(&held.paths, held.cut, destination, origin_cwd);
                }
            } else {
                s.paste_paths(&files, cut, destination, origin_cwd);
            }
        });
    }

    fn paste_paths(
        &mut self,
        paths: &[PathBuf],
        cut: bool,
        destination: PathBuf,
        origin_cwd: PathBuf,
    ) {
        let clipboard = Clipboard {
            paths: paths.to_vec(),
            cut,
        };
        let mut made: Vec<(PathBuf, String)> = Vec::new();
        let mut error = None;
        if clipboard.cut {
            for path in &clipboard.paths {
                if !fs::lexists(path) {
                    continue;
                }
                if path
                    .parent()
                    .is_some_and(|dir| same_folder(dir, &destination))
                {
                    continue;
                }
                let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                    continue;
                };
                if into_itself(path, &destination) {
                    error =
                        Some("A folder can’t move into itself or one of its folders.".to_owned());
                    break;
                }
                let target = destination.join(&name);
                if fs::lexists(&target) {
                    error = Some(format!(
                        "An item named “{name}” already exists in “{}”.",
                        destination.display()
                    ));
                    break;
                }
                if let Err(err) = rename_or_copy(path, &target) {
                    error = Some(format!("Couldn’t move “{name}”: {err}"));
                    break;
                }
                made.push((destination.clone(), name));
            }
            if error.is_none()
                && self
                    .clipboard
                    .as_ref()
                    .is_some_and(|held| held.cut && held.paths == clipboard.paths)
            {
                // A cut is pasted once — the app's own hold of it, when this paste was its.
                self.clipboard = None;
            }
        } else {
            for path in &clipboard.paths {
                if !fs::lexists(path) {
                    continue;
                }
                let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                    continue;
                };
                if into_itself(path, &destination) {
                    error =
                        Some("A folder can’t copy into itself or one of its folders.".to_owned());
                    break;
                }
                let new_name = paste_name(&destination, &name, fs::is_dir(path));
                match copy_entry(path, &destination.join(&new_name)) {
                    Ok(()) => made.push((destination.clone(), new_name)),
                    Err(err) => {
                        error = Some(format!("Couldn’t copy “{name}”: {err}"));
                        break;
                    }
                }
            }
        }
        self.finish_paste(made, error, &origin_cwd);
    }

    /// The listing id a made item answers to after the reload: its plain name in the folder
    /// on screen, or the search-style id when it was made in a folder below it — a duplicate
    /// of a search hit lands beside the hit, and a plain `f:name` would select nothing (or
    /// worse, a same-named row in the folder on screen).
    pub(super) fn id_for_made(&self, dir: &Path, name: &str) -> String {
        self.id_for_made_in(&self.cwd, dir, name)
    }

    pub(super) fn id_for_made_in(&self, cwd: &Path, dir: &Path, name: &str) -> String {
        if let Ok(rel) = dir.strip_prefix(cwd)
            && !rel.as_os_str().is_empty()
        {
            return super::entry::row_id(Some(&rel.to_string_lossy()), name);
        }
        super::entry::row_id(None, name)
    }

    /// Points new names beside the chosen rows at the rows themselves.
    pub fn make_aliases(&mut self) {
        if self.archive_read_only() {
            return;
        }
        let mut made = Vec::new();
        let mut error = None;
        for id in self.selected_ids() {
            let Some((path, name, is_dir)) = self.entry_snapshot(&id) else {
                continue;
            };
            let dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.cwd.clone());
            let new_name = free_name_with(&dir, &name, "alias", is_dir);
            if let Err(err) = make_link(&path, &dir.join(&new_name)) {
                error = Some(format!("Couldn’t alias “{name}”: {err}"));
                break;
            }
            made.push((dir, new_name));
        }
        self.finish_paste(made, error, &self.cwd.clone());
    }

    pub fn duplicate_selection(&mut self) {
        if self.archive_read_only() {
            return;
        }
        let mut made = Vec::new();
        let mut error = None;
        for id in self.selected_ids() {
            let Some((path, name, is_dir)) = self.entry_snapshot(&id) else {
                continue;
            };
            let dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.cwd.clone());
            let new_name = free_name(&dir, &name, is_dir);
            match copy_entry(&path, &dir.join(&new_name)) {
                Ok(()) => made.push((dir, new_name)),
                Err(err) => {
                    error = Some(format!("Couldn’t duplicate “{name}”: {err}"));
                    break;
                }
            }
        }
        self.finish_paste(made, error, &self.cwd.clone());
    }

    fn finish_paste(
        &mut self,
        made: Vec<(PathBuf, String)>,
        error: Option<String>,
        origin_cwd: &Path,
    ) {
        match &error {
            Some(message) => {
                self.deferred_error = Some((origin_cwd.to_path_buf(), message.clone()));
            }
            None => {
                if self
                    .deferred_error
                    .as_ref()
                    .is_some_and(|(folder, _)| folder == origin_cwd)
                {
                    self.deferred_error = None;
                }
            }
        }
        self.error = error;
        // The selection ids are relative to the folder the paste started in: install them
        // only while that folder is still on screen, or a same-named row elsewhere wins.
        if !made.is_empty() && self.cwd.as_path() == origin_cwd {
            self.pending_select = Some((
                made.iter()
                    .map(|(dir, name)| self.id_for_made_in(origin_cwd, dir, name))
                    .collect(),
                false,
            ));
        }
        self.reload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_names_meet_case_and_normalization_twins() {
        assert_eq!(folded_name("Notes.TXT"), folded_name("notes.txt"));
        // Composed and decomposed é plan as one name.
        assert_eq!(folded_name("caf\u{e9}.txt"), folded_name("cafe\u{301}.txt"));
        assert_eq!(folded_name("stra\u{df}e.txt"), "strasse.txt");
        assert_ne!(folded_name("notes.md"), folded_name("notes.txt"));
    }

    #[test]
    fn a_cut_marker_is_read_from_the_gnome_payload() {
        assert_eq!(gnome_cut(Some(b"cut\r\nfile:///a.txt\r\n")), Some(true));
        assert_eq!(gnome_cut(Some(b"copy\nfile:///a.txt\n")), Some(false));
        assert_eq!(gnome_cut(Some(b"other\r\n")), None);
        assert_eq!(gnome_cut(None), None);
    }

    #[test]
    fn a_file_uri_list_encodes_and_terminates_each_path() {
        let paths = vec![
            PathBuf::from("/home/you/a b.txt"),
            PathBuf::from("/home/you/café.txt"),
        ];
        assert_eq!(
            uri_list(&paths),
            "file:///home/you/a%20b.txt\r\nfile:///home/you/caf%C3%A9.txt\r\n"
        );
    }

    #[test]
    fn a_gnome_payload_names_its_own_files() {
        assert_eq!(
            gnome_files(b"cut\r\nfile:///tmp/a%20b.txt\r\nfile:///tmp/plain.txt\r\n"),
            vec![
                PathBuf::from("/tmp/a b.txt"),
                PathBuf::from("/tmp/plain.txt")
            ]
        );
        assert_eq!(gnome_files(b"copy\r\n"), Vec::<PathBuf>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_foreign_host_uri_is_not_a_local_file() {
        // Stripping a remote authority would retarget the paste at a same-named local
        // file; only empty/localhost authorities are local here.
        assert_eq!(
            gnome_files(b"cut\r\nfile://remote-host/tmp/a\r\nfile://localhost/tmp/b\r\n"),
            vec![PathBuf::from("/tmp/b")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_drive_and_unc_uris_decode_to_drive_paths() {
        assert_eq!(
            uri_rest_to_path(b"/C:/Users/u/a%20b.txt"),
            Some(PathBuf::from(r"C:\Users\u\a b.txt"))
        );
        assert_eq!(
            uri_rest_to_path(b"server/share/f.txt"),
            Some(PathBuf::from(r"\\server\share\f.txt"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_invalid_utf8_byte_survives_a_file_uri() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(OsString::from_vec(b"/tmp/\xff.txt".to_vec()));
        assert_eq!(file_uri(&path), "file:///tmp/%FF.txt");
    }

    #[cfg(unix)]
    #[test]
    fn a_backslash_in_a_unix_name_is_data_in_a_file_uri() {
        // On Unix a backslash is a filename character, not a separator: it percent-encodes
        // instead of becoming a path break that points at a different file.
        assert_eq!(
            file_uri(Path::new("/tmp/a\\b.txt")),
            "file:///tmp/a%5Cb.txt"
        );
    }

    #[test]
    fn a_path_under_home_is_copied_with_a_tilde() {
        let Some(home) = crate::app::home_dir() else {
            return;
        };
        let windows = cfg!(target_os = "windows");
        let expected = |path: &Path| {
            if windows {
                path.display().to_string()
            } else {
                "~/Projects/notes.md".to_string()
            }
        };
        let path = home.join("Projects").join("notes.md");
        assert_eq!(copy_path(&path), expected(&path));
        assert_eq!(
            copy_path(&home),
            if windows {
                home.display().to_string()
            } else {
                "~".to_string()
            }
        );
    }

    #[test]
    fn a_cross_device_rename_is_recognised() {
        // EXDEV is 18 on Unix; no fixture can put two tempdirs on different volumes, so the
        // classification the copy-then-remove fallback keys on is what is pinned here.
        #[cfg(unix)]
        assert!(cross_device(&io::Error::from_raw_os_error(18)));
        #[cfg(windows)]
        assert!(cross_device(&io::Error::from_raw_os_error(17)));
        assert!(!cross_device(&io::Error::from_raw_os_error(2)));
        assert!(!cross_device(&io::Error::new(
            io::ErrorKind::PermissionDenied,
            "no"
        )));
    }

    #[test]
    fn a_shell_path_is_quoted_only_when_it_needs_it() {
        assert_eq!(shell_quote("/home/you/notes.md"), "/home/you/notes.md");
        assert_eq!(shell_quote("~/notes.md"), "~/notes.md");
        // A tilde quoted in stays literal: it stays outside the quotes, the rest inside.
        assert_eq!(shell_quote("~/my notes.md"), "~/'my notes.md'");
        assert_eq!(
            shell_quote("/home/you/my notes.md"),
            "'/home/you/my notes.md'"
        );
        assert_eq!(
            shell_quote("/home/you/it's.txt"),
            "'/home/you/it'\\''s.txt'"
        );
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn a_path_outside_home_is_copied_whole() {
        let path = Path::new("/somewhere/else/notes.md");
        assert_eq!(copy_path(path), path.display().to_string());
    }
}
