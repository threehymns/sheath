use crate::app::App;
use crate::vfs as fs;
use rune::{ClipboardOffer, Tx};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a stamped source path carried when its request was accepted: the outer
/// `None` is unstamped (or a platform with no file identity to stamp), `Some(None)`
/// is a path where nothing stood then, and `Some(Some(identity))` is the entry that
/// stood there. Keeping "missing then" apart from "no identity support" matters: a
/// missing source stays ineligible even if a file appears at its path while the
/// request queues, while a present source on an identity-less platform proceeds.
pub(super) type SourceStamp = Option<Option<(u64, u64)>>;

/// The stamp for `path` right now (see [`SourceStamp`]).
pub(super) fn stamp_source(path: &Path) -> SourceStamp {
    #[cfg(any(unix, windows))]
    {
        Some(super::drop::file_identity(path))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}

/// Whether `path` still matches its stamp: an unstamped source has nothing to check,
/// a source that was missing at acceptance never matches, and a stamped source
/// matches only while the same entry stands at the path.
pub(super) fn stamp_matches(stamp: SourceStamp, path: &Path) -> bool {
    match stamp {
        None => true,
        Some(None) => false,
        Some(Some(id)) => super::drop::file_identity(path) == Some(id),
    }
}

#[derive(Clone, Debug)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    // The same paths in a set, built once by [`Clipboard::new`] beside the Vec (which keeps
    // paste order), so `is_cut` answers in O(1) instead of scanning the Vec per row asked.
    // Private, so the set and the Vec cannot drift apart: every hold is built through `new`.
    lookup: HashSet<PathBuf>,
    pub cut: bool,
    // Each path's [`SourceStamp`] when a paste request stamped it (see
    // [`Clipboard::stamp_sources`]), aligned with `paths`. The worker validates its
    // stamp before it touches a source, so a queued paste cannot act on a replacement
    // that took the path meanwhile.
    pub(super) sources: Vec<SourceStamp>,
    // This hold's offer token, minted by [`Clipboard::new`]: the landing spends the
    // held cut only when the finished paste carries this same token, so a same-paths
    // cut made again while the first moved (a new hold, a new token) is never spent
    // by the first cut's landing. `0` marks a system-sourced paste, whose offer this
    // app never minted and therefore cannot token-match (see `land_paste`).
    pub(super) token: u64,
}

impl Clipboard {
    pub fn new(paths: Vec<PathBuf>, cut: bool) -> Self {
        let lookup = paths.iter().cloned().collect();
        let sources = vec![None; paths.len()];
        Clipboard {
            paths,
            lookup,
            cut,
            sources,
            token: next_offer_token(),
        }
    }

    /// A paste accepted from the system clipboard: no token this app minted, so the
    /// landing identifies it by paths and stamps instead of by token.
    pub(super) fn system(paths: Vec<PathBuf>, cut: bool) -> Self {
        let lookup = paths.iter().cloned().collect();
        let sources = vec![None; paths.len()];
        Clipboard {
            paths,
            lookup,
            cut,
            sources,
            token: 0,
        }
    }

    /// Stamps each path with what stands there now (see [`stamp_source`]), so a worker
    /// starting the transfer later can refuse a replacement that took a path in the
    /// meantime — and a source that was missing at acceptance stays refused even if a
    /// file appears there before the worker runs.
    pub(super) fn stamp_sources(&mut self) {
        self.sources = self.paths.iter().map(|path| stamp_source(path)).collect();
    }

    /// Whether these sources were ever stamped (see [`Clipboard::stamp_sources`]): a
    /// hold built by [`Clipboard::new`] alone carries no stamps to compare against.
    pub(super) fn sources_stamped(&self) -> bool {
        self.sources.iter().any(|stamp| stamp.is_some())
    }
}

fn free_name_with(dir: &Path, name: &str, suffix: &str, is_dir: bool) -> String {
    free_name_claimed_with(dir, name, suffix, is_dir, &HashSet::new())
}

/// A file's stem and extension split at its last dot; a folder's dots are part of its name.
fn stem_and_extension(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        (name, "")
    } else {
        match name.rfind('.') {
            Some(0) | None => (name, ""),
            Some(at) => name.split_at(at),
        }
    }
}

/// As `free_name_with`, with the names a batch has already claimed in `dir` counted as taken
/// alongside what is on disk, so a planned batch numbers against its own earlier arrivals —
/// which are not on disk yet while the batch is only being planned. The claimed set holds
/// [`folded_name`]s, so a name claimed as `Notes.txt` also claims `notes.txt`: on a volume that
/// folds case the second arrival would otherwise overwrite the first instead of numbering.
fn free_name_claimed_with(
    dir: &Path,
    name: &str,
    suffix: &str,
    is_dir: bool,
    claimed: &HashSet<String>,
) -> String {
    // A folder's dots are part of its name, not an extension: `photos.2024` duplicates to
    // `photos.2024 copy`, where a file splits at its last dot and keeps the extension last.
    let (stem, extension) = stem_and_extension(name, is_dir);
    let mut candidate = format!("{stem} {suffix}{extension}");
    let mut n = 2;
    while claimed.contains(&folded_name(&candidate)) || fs::lexists(&dir.join(&candidate)) {
        candidate = format!("{stem} {suffix} {n}{extension}");
        n += 1;
    }
    candidate
}

pub(super) fn free_name(dir: &Path, name: &str, is_dir: bool) -> String {
    free_name_with(dir, name, "copy", is_dir)
}

/// A name folded for collision planning: lowercased, ß expanded, and combining marks
/// stripped, so normalization twins (`café` composed and decomposed) plan as one name on a
/// volume that would treat them as the same file. An approximation of filesystem folding,
/// not Unicode's full case folding.
pub(crate) fn folded_name(name: &str) -> String {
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

/// The next clipboard offer token (see [`Clipboard::token`]): process-wide, monotonic,
/// never zero.
fn next_offer_token() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The name a paste takes in `dir`: the source's own when that name is free there, a numbered
/// copy only when something already holds it. Pasting into the folder the item came from holds
/// its own name, so it numbers like a duplicate; pasting anywhere else keeps the name.
pub(super) fn paste_name(dir: &Path, name: &str, is_dir: bool) -> String {
    paste_name_claimed(dir, name, is_dir, &HashSet::new())
}

/// As `paste_name`, with the names an in-flight batch has already claimed in `dir` counted as
/// taken, so two sources arriving under one name number apart while the batch is still only
/// being planned and neither arrival is on disk to be found. The claimed set holds
/// [`folded_name`]s, as in `free_name_claimed_with`.
pub(super) fn paste_name_claimed(
    dir: &Path,
    name: &str,
    is_dir: bool,
    claimed: &HashSet<String>,
) -> String {
    if claimed.contains(&folded_name(name)) || fs::lexists(&dir.join(name)) {
        free_name_claimed_with(dir, name, "copy", is_dir, claimed)
    } else {
        name.to_owned()
    }
}

/// The exact names of everything in `dir` right now, read once. A batch planner snapshots
/// its destination a single time and numbers every arrival against the snapshot by hash,
/// instead of statting each candidate the disk still has to answer for. The names stay
/// exact — not folded — so a snapshot twin (`Notes.txt` on disk, `notes.txt` arriving)
/// does not number the arrival on a case-sensitive volume that would hold both.
pub(super) fn exact_listing(dir: &Path) -> HashSet<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return HashSet::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// As `paste_name_claimed`, with the names already in `dir` taken from an [`exact_listing`]
/// snapshot rather than probed one candidate at a time: a candidate is rejected when a
/// batch has already claimed its [`folded_name`] (planned arrivals are not on disk to be
/// found, and a folding volume would merge the twin into the first arrival) or when the
/// snapshot holds the candidate's exact name. Existing names are matched exactly, as the
/// probing path's `lexists` matched them, so pasting `notes.txt` beside `Notes.txt`
/// keeps its name on a case-sensitive volume. The chosen name still gets one final
/// `lexists`: a hit there means the snapshot went stale while the batch planned (or
/// could not be read), or the volume itself folds names the exact snapshot cannot see —
/// either way the answer falls back to the probing `paste_name_claimed`, whose per-
/// candidate `lexists` follows the volume, rather than trusting the snapshot.
pub(super) fn paste_name_claimed_snapshot(
    dir: &Path,
    name: &str,
    is_dir: bool,
    claimed: &HashSet<String>,
    existing: &HashSet<String>,
) -> String {
    if !claimed.contains(&folded_name(name)) && !existing.contains(name) {
        return if fs::lexists(&dir.join(name)) {
            paste_name_claimed(dir, name, is_dir, claimed)
        } else {
            name.to_owned()
        };
    }
    let (stem, extension) = stem_and_extension(name, is_dir);
    let mut candidate = format!("{stem} copy{extension}");
    let mut n = 2;
    loop {
        if !claimed.contains(&folded_name(&candidate)) && !existing.contains(candidate.as_str()) {
            break;
        }
        candidate = format!("{stem} copy {n}{extension}");
        n += 1;
    }
    if fs::lexists(&dir.join(&candidate)) {
        paste_name_claimed(dir, name, is_dir, claimed)
    } else {
        candidate
    }
}

/// The items left once every item sitting below another item in the batch is dropped: a folder
/// chosen together with something inside it (a search can select both) is acted on once, under
/// the folder, instead of the descendant failing on a path the folder's own move took away —
/// or, copied, straying to the destination's top level beside the folder it came from. "Below"
/// is a component prefix, so `foo/bar` sits under `foo` but `foobar` does not. `is_dir` says
/// which items can be ancestors: a file is never one. Archive entries pass their virtual inner
/// paths the same way, so extraction shares the rule.
pub(crate) fn without_descendants<T>(
    items: &[T],
    path: impl Fn(&T) -> &Path,
    is_dir: impl Fn(&T) -> bool,
) -> Vec<T>
where
    T: Clone,
{
    // The folder paths in a set, and each item checked against its own strict
    // ancestors only: the pairwise scan asked after every other item for every
    // item, so a batch of N paid N² path comparisons (10^8 at 10k, a select-all
    // paste) before a single file moved. `is_dir` is still asked once per item.
    // Folder paths are stored component-normalized (collected from their
    // components), and each ancestor is normalized the same way before lookup,
    // so a differently spelled descendant — `x//foo/baz` under `x/foo` — still
    // hits the set that its raw spelling would miss.
    fn normalized(path: &Path) -> PathBuf {
        path.components().collect()
    }
    let folders: HashSet<PathBuf> = items
        .iter()
        .filter(|item| is_dir(item))
        .map(&path)
        .filter(|path| !path.as_os_str().is_empty())
        .map(normalized)
        .collect();
    items
        .iter()
        .filter(|item| {
            let own = path(item);
            // Strict ancestors only, so the item itself never counts: twins of
            // one folder keep each other, as the pairwise rule's unequal-path
            // check kept them. An empty folder anchors nothing — empty paths
            // never enter the set above, so the empty ancestor ending a
            // relative chain never hits it either.
            !own.ancestors()
                .skip(1)
                .any(|ancestor| folders.contains(&normalized(ancestor)))
        })
        .cloned()
        .collect()
}

/// Whether two paths name the same folder, spelled however they came: canonical when the disk
/// answers, lexical otherwise. Identical spellings are the same folder however the disk would
/// answer, so they never pay for either canonicalize.
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// [`same_folder`] with `b`'s canonical form already computed (`None` when the disk did not
/// answer for it): per-move feedback asks after every carried source against one destination,
/// and re-canonicalizing that destination per source was the whole cost.
pub(crate) fn same_folder_canon(a: &Path, b: &Path, canon_b: Option<&Path>) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), canon_b) {
        (Ok(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// Whether copying or moving the real folder at `source` into `destination` would put it inside
/// itself. A link is a leaf whoever copies it, so only a folder that is not a link can swallow
/// its own destination.
pub(crate) fn into_itself(source: &Path, destination: &Path) -> bool {
    if fs::is_symlink(source) || !fs::is_dir(source) {
        return false;
    }
    into_itself_canon_dest(
        source,
        destination,
        fs::canonicalize(destination).ok().as_deref(),
    )
}

/// [`into_itself`] reusing the caller's already-computed canonical destination and the source's
/// link metadata (`is_symlink`/`is_dir` read off it, which for a non-link is the same answer
/// `metadata` gave): feedback runs this per carried source per pointer move.
pub(crate) fn into_itself_canon(
    source: &Path,
    destination: &Path,
    canon_destination: Option<&Path>,
    link_meta: &fs::Metadata,
) -> bool {
    if link_meta.file_type().is_symlink() || !link_meta.is_dir() {
        return false;
    }
    into_itself_canon_dest(source, destination, canon_destination)
}

fn into_itself_canon_dest(
    source: &Path,
    destination: &Path,
    canon_destination: Option<&Path>,
) -> bool {
    match (fs::canonicalize(source), canon_destination) {
        (Ok(source), Some(destination)) => destination.starts_with(&source),
        _ => destination.starts_with(source),
    }
}

/// The MIME type GNOME file managers read to tell a cut from a copy, and KDE's equivalent.
pub(super) const GNOME_COPY_MIME: &str = "x-special/gnome-copied-files";
pub(super) const KDE_CUT_MIME: &str = "application/x-kde-cutselection";

/// Whether a GNOME copied-files payload marks a cut: its first line is `cut` or `copy`.
pub(super) fn gnome_cut(data: Option<&[u8]>) -> Option<bool> {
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
pub(super) fn gnome_files(data: &[u8]) -> Vec<PathBuf> {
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

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn push_percent(out: &mut String, b: u8) {
    out.push('%');
    out.push(HEX[(b >> 4) as usize] as char);
    out.push(HEX[(b & 0xf) as usize] as char);
}

/// Reserved size for a URI list: `file://` plus CRLF per path on top of its bytes
/// (escapes grow past it, but one reservation beats regrowth per path).
fn uri_list_capacity(paths: &[PathBuf]) -> usize {
    paths.iter().map(|path| path.as_os_str().len() + 9).sum()
}

/// One `file://` URI per path, percent-encoded, CRLF-terminated: the `text/uri-list` shape
/// every file manager reads.
#[cfg(test)]
fn uri_list(paths: &[PathBuf]) -> String {
    let mut out = String::with_capacity(uri_list_capacity(paths));
    write_uri_list(&mut out, paths);
    out
}

fn write_uri_list(out: &mut String, paths: &[PathBuf]) {
    for path in paths {
        write_file_uri(out, path);
        out.push_str("\r\n");
    }
}

/// Appends a `file://` URI built from raw path bytes, percent-encoding everything the
/// text form keeps only as characters — byte for byte, so invalid UTF-8 survives intact.
#[cfg(unix)]
fn write_file_uri_bytes(out: &mut String, bytes: &[u8]) {
    // A UNC path (`//host/...`) makes the server the URI's authority.
    let (prefix, bytes) = if bytes.starts_with(b"//") {
        (
            "file://",
            &bytes[bytes.iter().take_while(|&&b| b == b'/').count()..],
        )
    } else if bytes.first() == Some(&b'/') {
        ("file://", bytes)
    } else {
        ("file:///", bytes)
    };
    out.push_str(prefix);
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
            out.push(b as char);
        } else {
            push_percent(out, b);
        }
    }
}

fn write_file_uri(out: &mut String, path: &Path) {
    // On Unix the URI is built from the path's own bytes: a name that is not valid UTF-8
    // percent-encodes byte for byte instead of collapsing to U+FFFD, which would name a
    // different file. Backslashes are data there and encode as `%5C`.
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        write_file_uri_bytes(out, path.as_os_str().as_bytes());
    }
    #[cfg(not(unix))]
    {
        // Backslashes are separators on Windows: only there are they turned into `/`.
        let text = path.display().to_string().replace('\\', "/");
        // A UNC path: the server becomes the URI's authority.
        let (prefix, text) = if text.starts_with("//") {
            ("file://", text.trim_start_matches('/'))
        } else if text.starts_with('/') {
            ("file://", text.as_str())
        } else {
            ("file:///", text.as_str())
        };
        out.push_str(prefix);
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
                out.push(ch);
            } else {
                let mut buf = [0u8; 4];
                for &byte in ch.encode_utf8(&mut buf).as_bytes() {
                    push_percent(out, byte);
                }
            }
        }
    }
}

#[cfg(test)]
fn file_uri(path: &Path) -> String {
    let mut out = String::with_capacity(path.as_os_str().len() + 7);
    write_file_uri(&mut out, path);
    out
}

/// The offer a Copy or Cut writes to the system clipboard: the files as a URI list, the
/// cut/copy markers other file managers read, and the paths as text for a terminal paste.
pub(super) fn clipboard_offer(paths: &[PathBuf], cut: bool) -> ClipboardOffer {
    // Resolve home once for the whole batch: `home_dir` stats the folder, and tilde
    // shortening every path would otherwise pay that stat per path.
    let home = crate::app::home_dir().map(|home| {
        home.to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_owned()
    });
    let text_paths: Vec<String> = paths
        .iter()
        .map(|path| copy_path_with_home(path, home.as_deref()))
        .collect();
    // The GNOME payload is the marker plus the URI list in one reserved buffer,
    // written once instead of formatting a copy of the whole list behind the marker.
    let mut gnome = String::with_capacity(uri_list_capacity(paths) + 6);
    gnome.push_str(if cut { "cut\r\n" } else { "copy\r\n" });
    write_uri_list(&mut gnome, paths);
    ClipboardOffer::new()
        .files(paths.iter().cloned())
        .mime(GNOME_COPY_MIME, gnome)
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

/// `copy_path` against a home folder resolved once for a batch (see `clipboard_offer`).
#[cfg(not(target_os = "windows"))]
pub(super) fn copy_path_with_home(path: &Path, home: Option<&str>) -> String {
    App::short_path_with_home(path, home)
}

#[cfg(target_os = "windows")]
pub(super) fn copy_path_with_home(path: &Path, _home: Option<&str>) -> String {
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
/// this copy itself made and leaves another process's entry at `to` untouched. A folder
/// copying into itself is refused here, once per top-level copy, so the recursion below
/// never rechecks each node it reaches.
pub(super) fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    if into_itself(from, to) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder can't copy into itself",
        ));
    }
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

/// Removes `path` and reports a failure instead of swallowing it, for the callers that must
/// know the removal landed — a cross-volume move whose copy succeeded is only a move once
/// the original is actually gone.
pub(super) fn remove_entry_checked(path: &Path) -> io::Result<()> {
    remove_entry(path)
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
    move_entry(from, to, None, false)
}

/// The error a worker reports for a source whose path no longer names the entry its
/// request captured: another entry replaced it while the transfer waited its turn.
pub(super) fn stale_source() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the item changed since the paste was requested",
    )
}

/// [`rename_or_copy`] for a transfer that queued behind other work: `expect` is
/// the [`SourceStamp`] the source carried when the press accepted it, rechecked
/// before the move and again before a cross-volume copy's removal of the original,
/// so a replacement that took the source path meanwhile is neither moved nor
/// removed. `no_replace` refuses a destination that appeared after planning instead
/// of replacing it, and removes a cross-volume folder's original entry by entry
/// (see [`snapshot_tree`]) rather than wholesale.
pub(super) fn rename_or_copy_checked(
    from: &Path,
    to: &Path,
    expect: SourceStamp,
    no_replace: bool,
) -> io::Result<()> {
    move_entry(from, to, expect, no_replace)
}

#[cfg(test)]
std::thread_local! {
    static BEFORE_CROSS_DEVICE_REMOVE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_before_cross_device_remove() {
    if let Some(hook) = BEFORE_CROSS_DEVICE_REMOVE.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

#[cfg(test)]
pub(super) fn rename_or_copy_checked_before_remove(
    from: &Path,
    to: &Path,
    expect: SourceStamp,
    no_replace: bool,
    before_remove: impl FnOnce() + 'static,
) -> io::Result<()> {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            BEFORE_CROSS_DEVICE_REMOVE.with(|slot| slot.borrow_mut().take());
        }
    }
    BEFORE_CROSS_DEVICE_REMOVE.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(before_remove));
    });
    let _clear = Clear;
    move_entry(from, to, expect, no_replace)
}

fn move_entry(from: &Path, to: &Path, expect: SourceStamp, no_replace: bool) -> io::Result<()> {
    if !stamp_matches(expect, from) {
        return Err(stale_source());
    }
    let renamed = if no_replace {
        rename_no_replace(from, to)
    } else {
        fs::rename(from, to)
    };
    match renamed {
        Ok(()) => Ok(()),
        Err(err) if cross_device(&err) => {
            // Snapshot before the copy: a folder's entry identity alone cannot prove
            // its contents are still the copied ones (a file created inside it while
            // the copy runs leaves the folder's own stamp untouched), so the removal
            // below takes only the entries this snapshot saw. Not on the web: its
            // removals queue in the browser one by one and settle nothing, so the
            // per-entry removal could report success while a queued parent removal
            // is refused — there the single recursive removal below is the move.
            let snapshot = if no_replace && !cfg!(target_arch = "wasm32") {
                snapshot_tree(from)?
            } else {
                None
            };
            copy_entry(from, to)?;
            #[cfg(test)]
            run_before_cross_device_remove();
            // The copy read whatever the path named when it opened it, and the removal
            // below deletes by path: recheck, so a replacement that took the path while
            // the copy ran is left standing beside the copy (the caller hears the move
            // could not finish, as with a removal failure).
            if !stamp_matches(expect, from) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "copied to “{}” but the original “{}” changed before it could be removed",
                        to.display(),
                        from.display()
                    ),
                ));
            }
            let removed = match &snapshot {
                Some(entries) => remove_snapshot(entries),
                None => remove_entry_checked(from),
            };
            // A removal failure is the caller's to hear about: the copy at `to` stands
            // either way (a recursive removal may already have taken some of the source,
            // so rolling the destination back could lose the only whole copy).
            removed.map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!(
                        "copied to “{}” but couldn’t remove the original “{}”: {err}",
                        to.display(),
                        from.display()
                    ),
                )
            })
        }
        Err(err) => Err(err),
    }
}

/// The version of a non-folder entry as the copy read it: its length and modified
/// time. Identity alone cannot prove the bytes copied are the bytes now at the
/// path — an editor rewriting the file in place keeps its inode — so removal
/// rechecks the version too. Folders carry none: their contents are the version,
/// checked entry by entry (and a new entry refuses the folder's own removal).
type CopiedVersion = Option<(u64, SystemTime)>;

fn copied_version(meta: &fs::Metadata) -> CopiedVersion {
    if meta.is_dir() && !meta.file_type().is_symlink() {
        None
    } else {
        Some((meta.len(), meta.modified().ok()?))
    }
}

/// The entries of the real folder at `root` (itself last), each with its stamp and
/// copied version, for [`remove_snapshot`]: `None` when `root` is not a real folder,
/// whose removal the stamp check above already covers. Links are leaves here, as
/// everywhere.
fn snapshot_tree(root: &Path) -> io::Result<Option<Vec<(PathBuf, SourceStamp, CopiedVersion)>>> {
    fn walk(path: &Path, out: &mut Vec<(PathBuf, SourceStamp, CopiedVersion)>) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() && !meta.file_type().is_symlink() {
            for entry in fs::read_dir(path)? {
                walk(&entry?.path(), out)?;
            }
        }
        out.push((
            path.to_path_buf(),
            stamp_source(path),
            copied_version(&meta),
        ));
        Ok(())
    }
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Ok(None);
    }
    let mut entries = Vec::new();
    walk(root, &mut entries)?;
    Ok(Some(entries))
}

/// Removes a snapshot's entries deepest first, each only while it still matches its
/// stamp and copied version: an entry created after the snapshot was taken is never
/// in the list, so it survives — its parent folder's own removal then refuses (not
/// empty) and the caller reports the incomplete move with the destination copy
/// standing. A file rewritten after the copy keeps its stamp but not its version,
/// so it too survives and the move reports incomplete.
fn remove_snapshot(entries: &[(PathBuf, SourceStamp, CopiedVersion)]) -> io::Result<()> {
    for (path, stamp, version) in entries {
        if !stamp_matches(*stamp, path) {
            return Err(stale_source());
        }
        if let Some((len, modified)) = version {
            let meta = fs::symlink_metadata(path)?;
            if meta.len() != *len || meta.modified().ok().as_ref() != Some(modified) {
                return Err(stale_source());
            }
        }
        if fs::is_symlink(path) || !fs::is_dir(path) {
            fs::remove_file(path)?;
        } else {
            fs::remove_dir(path)?;
        }
    }
    Ok(())
}

/// Renames `from` to `to` refusing to replace whatever stands at `to`: the check and
/// the rename are one operation where the platform offers one, so a destination that
/// appears after a cut's planning keeps its occupant. The cross-volume copy a move
/// falls back on claims its destination exclusively either way.
#[cfg(target_os = "linux")]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    // Linux's renameat2 with RENAME_NOREPLACE, through the libc the binary already
    // links: no new dependency for one syscall. AT_FDCWD is -100.
    unsafe extern "C" {
        fn renameat2(
            olddirfd: std::os::raw::c_int,
            oldpath: *const std::os::raw::c_char,
            newdirfd: std::os::raw::c_int,
            newpath: *const std::os::raw::c_char,
            flags: std::os::raw::c_uint,
        ) -> std::os::raw::c_int;
    }
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "a path contains a NUL byte");
    let c_from = std::ffi::CString::new(from.as_os_str().as_bytes()).map_err(|_| invalid())?;
    let c_to = std::ffi::CString::new(to.as_os_str().as_bytes()).map_err(|_| invalid())?;
    let rc = unsafe { renameat2(-100, c_from.as_ptr(), -100, c_to.as_ptr(), 1) };
    if rc == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    // ENOSYS: a kernel without renameat2. The refused check then stands alone before an
    // ordinary rename, which is the best such a system can promise.
    if err.raw_os_error() == Some(38) {
        if fs::lexists(to) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the destination already exists",
            ));
        }
        return fs::rename(from, to);
    }
    Err(err)
}

/// Claims `to` exclusively with a placeholder of `from`'s shape, renames onto it (a
/// rename replaces an empty folder or a file, but nothing else of ours), and takes the
/// placeholder back if the rename failed: a destination anyone else put there refuses
/// the claim and is never replaced. The placeholder is removed only while it is still
/// the placeholder this call made.
#[cfg(all(unix, not(target_os = "linux")))]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    let is_dir = meta.is_dir() && !meta.file_type().is_symlink();
    if is_dir {
        fs::create_dir(to)?;
    } else {
        create_restricted(to)?;
    }
    let placeholder = super::drop::file_identity(to);
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(err) => {
            if placeholder.is_some() && super::drop::file_identity(to) == placeholder {
                if is_dir {
                    let _ = fs::remove_dir(to);
                } else {
                    let _ = fs::remove_file(to);
                }
            }
            Err(err)
        }
    }
}

/// Windows' move without REPLACE_EXISTING: the existence check and the rename are
/// the one `MoveFileExW` call, so a destination created in between refuses with
/// `ERROR_ALREADY_EXISTS` instead of being replaced (as `fs::rename` would).
#[cfg(windows)]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let mut from_wide: Vec<u16> = from.as_os_str().encode_wide().collect();
    from_wide.push(0);
    let mut to_wide: Vec<u16> = to.as_os_str().encode_wide().collect();
    to_wide.push(0);
    if unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    if fs::lexists(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the destination already exists",
        ));
    }
    fs::rename(from, to)
}

fn copy_entry_inner(from: &Path, to: &Path) -> io::Result<()> {
    // One stat per node decides the branch and, for a folder or file, is the
    // metadata preserved at the destination; only a link's target is probed.
    let meta = fs::symlink_metadata(from)?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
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
    if file_type.is_dir() {
        // A granted folder the browser has not listed yet reads as empty through read_dir,
        // which would copy (and, for a cut, then delete) an empty shell. The listing gate
        // asks for the listings and WouldBlocks until they land; native builds always pass.
        fs::require_listed_subtree(from)?;
        // The destination is claimed before the source is listed, so a caller's name
        // check has the shortest window to be raced in; `create_dir` fails exclusive.
        // (A destination inside the source was refused by `copy_entry` above.)
        create_restricted_dir(to)?;
        let copied = (|| {
            let entries: Vec<PathBuf> = fs::read_dir(from)?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<io::Result<Vec<_>>>()?;
            for entry in &entries {
                let name = entry.file_name().expect("a listed entry has a name");
                copy_entry_inner(entry, &to.join(name))?;
            }
            // The source's mode and time land last: filling the folder stamps its time
            // anew, and a source mode without owner write must not keep its own children
            // out. Created restrictive (above), the folder never stands at the umask's
            // looser mode with copied contents inside.
            preserve_entry_metadata(to, &meta)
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
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        copy_file(from, to, &meta)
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
fn copy_file(from: &Path, to: &Path, meta: &fs::Metadata) -> io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut dest = create_restricted(to)?;
    let copied: io::Result<()> = io::copy(&mut source, &mut dest).and_then(|_| {
        // The time and mode land on the still-open copy: the same stamp the
        // by-path preserve pass applied after closing it, with no extra
        // metadata call on the source and no reopen of the destination.
        if let Ok(modified) = meta.modified() {
            dest.set_times(fs::FileTimes::new().set_modified(modified))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            dest.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777))?;
        }
        #[cfg(not(unix))]
        dest.set_permissions(meta.permissions())?;
        Ok(())
    });
    drop(dest);
    match copied {
        Ok(()) => Ok(()),
        Err(err) => Err(copy_cleanup_error(to, err)),
    }
}

/// The web build's tree has no `create_new`: the name is checked, then the copy runs, and
/// a failure removes what the copy may have made.
#[cfg(target_arch = "wasm32")]
fn copy_file(from: &Path, to: &Path, _meta: &fs::Metadata) -> io::Result<()> {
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

/// Puts the source's modified time and (on unix) its mode onto the copy at `to`. The time is
/// set before the mode, while a read-only source mode may still let the copy be opened.
#[cfg(unix)]
fn preserve_entry_metadata(to: &Path, meta: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if let Ok(modified) = meta.modified() {
        set_modified_time(to, modified)?;
    }
    fs::set_permissions(to, fs::Permissions::from_mode(meta.mode() & 0o777))
}

#[cfg(not(unix))]
fn preserve_entry_metadata(to: &Path, meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(modified) = meta.modified() {
        set_modified_time(to, modified)?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (to, meta);
    Ok(())
}

/// Stamps `modified` as a folder's mtime. A read-open is asked for first — folders never
/// open for writing, so a write-open would only fail first — and a write-only entry
/// falls back to a write-open, which still stamps a time the owner sets.
#[cfg(not(target_arch = "wasm32"))]
fn set_modified_time(to: &Path, modified: SystemTime) -> io::Result<()> {
    let times = fs::FileTimes::new().set_modified(modified);
    match fs::File::open(to) {
        Ok(file) => file.set_times(times),
        Err(_) => fs::OpenOptions::new()
            .write(true)
            .open(to)?
            .set_times(times),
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
        while fs::lexists(&self.cwd.join(&name)) {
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

    /// The path Copy Path carries for a row. Inside an archive a row's path runs through
    /// the archive file (`…/a.zip/inner`) and names nothing on disk, so the archive itself
    /// stands in for every entry: the one real path an entry lives at.
    pub(crate) fn copied_path(&self, path: &Path) -> PathBuf {
        #[cfg(not(target_arch = "wasm32"))]
        if self.in_archive()
            && self.archive_inner(path).is_some()
            && let Some(archive) = &self.archive
        {
            return archive.file.clone();
        }
        path.to_path_buf()
    }

    pub fn copy_paths(&mut self, tx: &mut Tx) {
        let mut text = String::new();
        let mut first = true;
        for entry in self.listing.selected_rows() {
            if !first {
                text.push('\n');
            }
            first = false;
            let path = self.copied_path(&entry.path);
            text.push_str(&copy_path(&path));
        }
        if first {
            return;
        }
        tx.copy(text);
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
            .listing
            .selected_rows()
            .map(|entry| entry.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        // The system clipboard gets the same offer: file URLs for another file manager, the
        // GNOME/KDE cut markers so it knows a cut from a copy, and the paths as text for a
        // terminal. The app's own clipboard keeps the cut-dimming and the fallback paste.
        tx.copy_formats(clipboard_offer(&paths, cut));
        let mut clipboard = Clipboard::new(paths, cut);
        if cut {
            // A cut's stamp identifies this offer at landing (see `land_paste`): a
            // same-paths cut made again while the first is moving stamps the new
            // entry, which is how the landing tells the two offers apart. A copy is
            // never spent, so it pays no stamp.
            clipboard.stamp_sources();
        }
        self.clipboard = Some(clipboard);
        self.clear_error();
    }

    pub fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.cut && clipboard.lookup.contains(path))
    }

    // A single chosen folder takes the paste; anything else lands in the folder on screen.
    fn paste_destination(&self) -> PathBuf {
        if self.selection_len() == 1
            && let Some(entry) = self.listing.selected_rows().next()
            && entry.is_dir
        {
            return entry.path.clone();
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
                            if s.scan_outstanding() {
                                s.deferred_errors
                                    .insert(origin_cwd.clone(), (message.clone(), true));
                            }
                            s.error = Some(message);
                        } else if let Some(held) = internal {
                            s.paste_paths(held, destination, origin_cwd);
                        }
                    } else {
                        s.paste_paths(Clipboard::system(files, cut), destination, origin_cwd);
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
        tx.read_clipboard(move |s: &mut App, content, _tx| {
            let files: Vec<PathBuf> = content.files().to_vec();
            if files.is_empty() {
                if let Some(held) = internal {
                    s.paste_paths(held, destination, origin_cwd);
                }
            } else {
                s.paste_paths(Clipboard::system(files, cut), destination, origin_cwd);
            }
        });
    }

    /// Snapshots the paste and hands the batch to the transfer worker
    /// (`paste::Paster`): planning and copying/moving run there, so this press returns in
    /// milliseconds however large the tree is, and the landing poll spends a landed cut
    /// and runs `finish_paste` when the worker reports back.
    fn paste_paths(&mut self, clipboard: Clipboard, destination: PathBuf, origin_cwd: PathBuf) {
        // The clipboard travels as accepted: an internal hold keeps its offer token
        // (see `Clipboard::token`), a system offer keeps its tokenless marking.
        let search = self.search_binding();
        self.paster
            .request_paste_search(origin_cwd, destination, clipboard, search);
    }

    /// The search on screen right now, for a transfer's landing to bind its selection
    /// to: `Some(query)` while a search shows, `None` outside one.
    fn search_binding(&self) -> Option<String> {
        self.listing
            .is_searching()
            .then(|| self.search_applied.clone())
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
            // Same escaping as the row constructors (`entry::row_id`), so a made
            // or pasted row's id matches the id a fresh scan would build for it — a colon
            // in a folder or file name must not alias two different rows to one id.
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
        self.finish_paste(made, error, &self.cwd.clone(), None);
    }

    pub fn duplicate_selection(&mut self) {
        if self.archive_read_only() {
            return;
        }
        // The copies are the transfer worker's (`paste::Paster`), and its landing runs
        // `finish_paste` as this press used to. What the press settles now is each
        // chosen entry's identity: the worker refuses to copy a replacement that took
        // a chosen path while the job waited, and chooses each copy's name when it
        // starts that copy, so a second Duplicate pressed before the first copy lands
        // numbers against it instead of failing on its name.
        let origin_cwd = self.cwd.clone();
        let mut items = Vec::new();
        for id in self.selected_ids() {
            let Some((path, name, is_dir)) = self.entry_snapshot(&id) else {
                continue;
            };
            let dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.cwd.clone());
            let identity = stamp_source(&path);
            let dir_stamp = stamp_source(&dir);
            items.push(super::paste::DuplicateItem {
                path,
                dir,
                dir_stamp,
                name,
                is_dir,
                identity,
            });
        }
        let search = self.search_binding();
        self.paster
            .request_duplicate_search(origin_cwd, items, search);
    }

    pub(super) fn finish_paste(
        &mut self,
        made: Vec<(PathBuf, String)>,
        error: Option<String>,
        origin_cwd: &Path,
        search: Option<&str>,
    ) {
        match &error {
            Some(message) => {
                // Displayed below as the banner, and protected by this entry only
                // from the reload at the end of this call.
                self.deferred_errors
                    .insert(origin_cwd.to_path_buf(), (message.clone(), true));
            }
            None => {
                self.deferred_errors.remove(origin_cwd);
            }
        }
        self.error = error;
        // The selection ids are relative to the folder the paste started in: install them
        // only while that folder is still on screen, or a same-named row elsewhere wins.
        // A search id additionally needs its search still on screen: the query may have
        // been cleared (and a folder row chosen in its place) while the transfer ran,
        // and an ID no listing can find would clear that newer selection at the scan.
        if !made.is_empty() && self.cwd.as_path() == origin_cwd {
            let ids: Vec<String> = made
                .iter()
                .map(|(dir, name)| self.id_for_made_in(origin_cwd, dir, name))
                .filter(|id| {
                    !super::entry::is_search_id(id)
                        || (self.listing.is_searching()
                            && search.is_none_or(|query| self.search_applied == query))
                })
                .collect();
            if !ids.is_empty() {
                self.pending_select = Some((ids, false));
            }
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
    fn descendants_of_a_selected_folder_drop_but_prefix_cousins_stay() {
        let items: Vec<(PathBuf, bool)> = vec![
            (PathBuf::from("/x/foo"), true),
            (PathBuf::from("/x/foo/bar.txt"), false),
            (PathBuf::from("/x/foo/deep/nested.txt"), false),
            (PathBuf::from("/x/foobar"), true),
            (PathBuf::from("/x/foobar/baz.txt"), false),
            (PathBuf::from("/x/lone.txt"), false),
        ];
        let kept = without_descendants(&items, |(path, _)| path.as_path(), |(_, is_dir)| *is_dir);
        let kept: Vec<&Path> = kept.iter().map(|(path, _)| path.as_path()).collect();
        assert_eq!(
            kept,
            vec![
                Path::new("/x/foo"),
                Path::new("/x/foobar"),
                Path::new("/x/lone.txt"),
            ],
            "a component prefix decides, so `foobar` is no cousin of `foo/bar.txt`"
        );
    }

    #[test]
    fn descendant_twins_empty_paths_and_case_keep_their_items() {
        let items: Vec<(PathBuf, bool)> = vec![
            (PathBuf::from(""), true),
            (PathBuf::from("foo/bar.txt"), false),
            (PathBuf::from("/x/foo"), true),
            (PathBuf::from("/x/foo"), true),
            (PathBuf::from("/x/foo/bar.txt"), false),
            (PathBuf::from("/x//foo/baz.txt"), false),
            (PathBuf::from("/X/foo/bar.txt"), false),
        ];
        let kept = without_descendants(&items, |(path, _)| path.as_path(), |(_, is_dir)| *is_dir);
        let kept: Vec<&Path> = kept.iter().map(|(path, _)| path.as_path()).collect();
        assert_eq!(
            kept,
            vec![
                Path::new(""),
                Path::new("foo/bar.txt"),
                Path::new("/x/foo"),
                Path::new("/x/foo"),
                Path::new("/X/foo/bar.txt"),
            ],
            "an empty folder anchors nothing, twins keep each other, a differently \
             spelled descendant still drops, and case still decides"
        );
    }

    #[test]
    fn a_claimed_folded_name_numbers_its_twin_before_anything_lands() {
        let dir = tempfile::tempdir().unwrap();
        let claimed: HashSet<String> = [folded_name("Notes.txt")].into_iter().collect();
        assert_eq!(
            paste_name_claimed(dir.path(), "notes.txt", false, &claimed),
            "notes copy.txt",
            "the twin numbers against the folded claim, not only the disk"
        );
        assert_eq!(
            paste_name_claimed(dir.path(), "other.txt", false, &claimed),
            "other.txt",
            "an unclaimed name keeps its own"
        );
    }

    #[test]
    fn a_snapshot_listing_numbers_against_what_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"").unwrap();
        std::fs::write(dir.path().join("notes copy.txt"), b"").unwrap();
        let existing = exact_listing(dir.path());
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "notes.txt", false, &HashSet::new(), &existing),
            "notes copy 2.txt",
            "numbering follows the snapshot without probing each copy on disk"
        );
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "other.txt", false, &HashSet::new(), &existing),
            "other.txt",
            "an unlisted name keeps its own"
        );
    }

    #[test]
    fn an_exact_snapshot_keeps_names_a_folded_snapshot_would_number() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Notes.txt"), b"").unwrap();
        let existing = exact_listing(dir.path());
        // Only a volume that tells `Notes.txt` and `notes.txt` apart can tell an exact
        // snapshot from a folded one; on a folding volume the final `lexists` rightly
        // numbers the arrival instead.
        if !fs::lexists(&dir.path().join("notes.txt")) {
            assert_eq!(
                paste_name_claimed_snapshot(
                    dir.path(),
                    "notes.txt",
                    false,
                    &HashSet::new(),
                    &existing
                ),
                "notes.txt",
                "pasting beside a case twin keeps its own name, as the probing path did"
            );
        }
        std::fs::write(dir.path().join("notes.txt"), b"").unwrap();
        std::fs::write(dir.path().join("Notes copy.txt"), b"").unwrap();
        let existing = exact_listing(dir.path());
        if !fs::lexists(&dir.path().join("notes copy.txt")) {
            assert_eq!(
                paste_name_claimed_snapshot(
                    dir.path(),
                    "notes.txt",
                    false,
                    &HashSet::new(),
                    &existing
                ),
                "notes copy.txt",
                "a numbered candidate matching only by folding is not rejected either"
            );
        }
    }

    #[test]
    fn a_stale_snapshot_falls_back_when_a_collision_lands_after_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"").unwrap();
        let existing = exact_listing(dir.path());
        std::fs::write(dir.path().join("notes copy.txt"), b"").unwrap();
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "notes.txt", false, &HashSet::new(), &existing),
            "notes copy 2.txt",
            "the final lexists catches a copy that landed after the snapshot"
        );
        let existing = exact_listing(dir.path());
        std::fs::write(dir.path().join("other.txt"), b"").unwrap();
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "other.txt", false, &HashSet::new(), &existing),
            "other copy.txt",
            "the final lexists also catches the arrival's own name landing late"
        );
    }

    #[test]
    fn a_snapshot_of_an_empty_folder_keeps_the_arrivals_name() {
        let dir = tempfile::tempdir().unwrap();
        let existing = exact_listing(dir.path());
        assert!(existing.is_empty(), "an empty folder snapshots empty");
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "notes.txt", false, &HashSet::new(), &existing),
            "notes.txt",
            "an empty snapshot keeps the arrival's own name"
        );
        assert_eq!(
            paste_name_claimed_snapshot(
                dir.path(),
                "notes.txt",
                false,
                &HashSet::new(),
                &HashSet::new()
            ),
            "notes.txt",
            "an empty existing set passed directly does the same"
        );
    }

    #[test]
    fn a_snapshot_listing_numbers_a_folder_against_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("photos.2024")).unwrap();
        let existing = exact_listing(dir.path());
        assert_eq!(
            paste_name_claimed_snapshot(
                dir.path(),
                "photos.2024",
                true,
                &HashSet::new(),
                &existing
            ),
            "photos.2024 copy",
            "a folder's dots are part of its name in a snapshot numbering too"
        );
    }

    #[test]
    fn a_snapshot_numbers_against_a_folded_claimed_twin() {
        let dir = tempfile::tempdir().unwrap();
        let claimed: HashSet<String> = [folded_name("Notes.txt")].into_iter().collect();
        let existing = exact_listing(dir.path());
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "notes.txt", false, &claimed, &existing),
            "notes copy.txt",
            "a claimed twin numbers even though no exact name is on disk"
        );
        assert_eq!(
            paste_name_claimed_snapshot(dir.path(), "Notes.txt", false, &claimed, &existing),
            "Notes copy.txt",
            "the claim folds both ways round"
        );
    }

    #[test]
    #[ignore = "perf bench: cargo test --release --lib perf_paste_name_collisions -- --ignored --nocapture"]
    fn perf_paste_name_collisions() {
        for (copies, batch) in [(10usize, 100usize), (10, 1000), (100, 1000), (1000, 1000)] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("notes.txt"), b"").unwrap();
            std::fs::write(dir.path().join("notes copy.txt"), b"").unwrap();
            for n in 2..copies {
                std::fs::write(dir.path().join(format!("notes copy {n}.txt")), b"").unwrap();
            }
            let reps = if batch >= 1000 { 3 } else { 5 };
            let mut times = Vec::new();
            for _ in 0..reps {
                let started = std::time::Instant::now();
                let existing = exact_listing(dir.path());
                let mut claimed: HashSet<String> = HashSet::new();
                let mut names = Vec::with_capacity(batch);
                for _ in 0..batch {
                    let name = paste_name_claimed_snapshot(
                        dir.path(),
                        "notes.txt",
                        false,
                        &claimed,
                        &existing,
                    );
                    claimed.insert(folded_name(&name));
                    names.push(name);
                }
                times.push(started.elapsed());
                assert_eq!(names.iter().collect::<HashSet<_>>().len(), batch);
                std::hint::black_box(&names);
            }
            times.sort();
            let median = times[times.len() / 2];
            eprintln!(
                "perf_paste_name_collisions K={copies} M={batch} median_ms={:.3}",
                median.as_secs_f64() * 1000.0
            );
        }
    }

    #[test]
    fn a_path_outside_home_is_copied_whole() {
        let path = Path::new("/somewhere/else/notes.md");
        assert_eq!(copy_path(path), path.display().to_string());
    }

    #[test]
    fn copying_a_folder_into_itself_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("inner.txt"), b"inside").unwrap();
        let dest = src.join("x");
        let err = copy_entry(&src, &dest).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(!fs::lexists(&dest), "nothing was created inside the source");
        assert_eq!(fs::read_to_string(src.join("inner.txt")).unwrap(), "inside");
    }

    /// Manual benchmark: copying a tree with `copy_entry`. Times only the copy
    /// of three fixtures built once outside the timed region (a flat folder of
    /// 2000 empty files, a nested folder of ~1100 folders, and a 60-deep
    /// chain), each into a fresh destination that is removed after its sample
    /// is taken, so per-node path checks in the recursion are what the samples
    /// measure. Unix-only: copying a directory here preserves its timestamps on
    /// the way, which is unsupported (and panics in the warm-up) on Windows.
    ///
    /// ```sh
    /// cargo test --release --lib perf_copy_tree -- --ignored --nocapture --test-threads=1
    /// ```
    #[cfg(unix)]
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_copy_tree() {
        fn bench_copy(label: &str, src: &Path) {
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("warmup");
            copy_entry(src, &dest).unwrap();
            std::hint::black_box(&dest);
            fs::remove_dir_all(&dest).unwrap();
            let mut samples = Vec::new();
            for rep in 0..7 {
                let dest = root.path().join(format!("copy{rep}"));
                let at = std::time::Instant::now();
                copy_entry(src, &dest).unwrap();
                let elapsed = at.elapsed().as_secs_f64() * 1e3;
                std::hint::black_box(&dest);
                samples.push(elapsed);
                fs::remove_dir_all(&dest).unwrap();
            }
            samples.sort_by(f64::total_cmp);
            let median = samples[samples.len() / 2];
            eprintln!(
                "perf_copy_tree {label}: median {median:.3} ms \
                 (samples: {samples:.3?} ms)"
            );
            std::hint::black_box(median);
        }

        let fixture = tempfile::tempdir().unwrap();
        let base = fixture.path();

        let flat = base.join("flat-src");
        fs::create_dir(&flat).unwrap();
        for i in 0..2000 {
            fs::write(flat.join(format!("f{i:04}.txt")), b"").unwrap();
        }
        bench_copy("flat 2000 files", &flat);

        let nested = base.join("nested-src");
        fs::create_dir(&nested).unwrap();
        for a in 0..33 {
            let mid = nested.join(format!("a{a:02}"));
            fs::create_dir(&mid).unwrap();
            for b in 0..33 {
                let leaf = mid.join(format!("b{b:02}"));
                fs::create_dir(&leaf).unwrap();
                fs::write(leaf.join("leaf.txt"), b"").unwrap();
            }
        }
        bench_copy("nested ~1100 dirs", &nested);

        let deep = base.join("deep-src");
        fs::create_dir(&deep).unwrap();
        let mut cur = deep.clone();
        for i in 0..60 {
            cur = cur.join(format!("d{i:02}"));
            fs::create_dir(&cur).unwrap();
        }
        fs::write(cur.join("bottom.txt"), b"").unwrap();
        bench_copy("60-deep chain", &deep);
    }

    /// Manual benchmark: `uri_list` and `clipboard_offer` over 20,000 paths with spaces and
    /// non-ASCII names, built once outside the timed region (7 samples, median printed).
    ///
    /// ```sh
    /// cargo test --release --lib perf_uri_list_large -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "manual benchmark; reports measurements, not a timing threshold"]
    fn perf_uri_list_large() {
        fn median(label: &str, mut run: impl FnMut() -> usize) {
            std::hint::black_box(run());
            let mut samples = Vec::new();
            for _ in 0..7 {
                let at = std::time::Instant::now();
                let len = run();
                samples.push(at.elapsed().as_secs_f64() * 1e3);
                std::hint::black_box(len);
            }
            samples.sort_by(f64::total_cmp);
            eprintln!(
                "perf_uri_list_large {label}: median {:.3} ms (samples: {samples:.3?} ms)",
                samples[samples.len() / 2]
            );
        }
        let base = crate::app::home_dir().unwrap_or_else(|| PathBuf::from("/home/you"));
        let paths: Vec<PathBuf> = (0..20_000)
            .map(|i| base.join(format!("some file {i} café.txt")))
            .collect();
        median("uri_list 20000 paths", || uri_list(&paths).len());
        median("clipboard_offer 20000 paths", || {
            let offer = clipboard_offer(&paths, false);
            std::hint::black_box(&offer);
            paths.len()
        });
    }
}
